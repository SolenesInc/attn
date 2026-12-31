use attn_foundation::modeltiers::LIGHT;
use attn_harness::harness::{Adapter, Harness as Known, Installation};
use attn_protocol::{Harness, HarnessAdapter, HarnessOptions, HarnessProvider};
use attn_rt::CancelCtx;

use attnd_base::plugins::harness_catalog::hash;

pub async fn harness_record(ctx: &CancelCtx, h: &Known) -> Harness {
    let named = h
        .provider
        .as_ref()
        .filter(|provider| !provider.id.is_empty());
    let mut record = Harness {
        id: h.id.clone(),
        name: h.display_name.clone(),
        logo: hash(&h.logo),
        provider: named.map(|provider| HarnessProvider {
            id: provider.id.clone(),
            name: provider.name.clone(),
            logo: hash(&provider.logo),
        }),
        ..Harness::default()
    };
    if let Some(terminal) = &h.terminal {
        record.terminal = Some(adapter_record(ctx, terminal.as_ref()).await);
    }
    if let Some(chat) = &h.chat {
        record.chat = Some(adapter_record(ctx, chat.as_ref()).await);
    }
    record
}

async fn adapter_record(ctx: &CancelCtx, a: &dyn Adapter) -> HarnessAdapter {
    let facts = a.facts();
    let health = a.health(ctx).await;
    let options = &facts.options;
    let activity_effort = facts.tier_efforts.get(LIGHT).copied();
    HarnessAdapter {
        offered: health.offered,
        installation: match health.installation {
            Installation::Installed => attn_protocol::HarnessInstallation::Installed,
            Installation::Missing => attn_protocol::HarnessInstallation::Missing,
            Installation::Unknown => attn_protocol::HarnessInstallation::Checking,
        },
        options: HarnessOptions {
            resume: options.resume,
            yolo: options.yolo,
            auto_approve: options.auto_approve || options.auto_approve_unreviewed,
            auto_approve_unreviewed: options.auto_approve_unreviewed,
            automation_executable: options.automation_executable,
            initial_prompt: options.initial_prompt,
            launch_instructions: options.launch_instructions,
            model_pin: options.model_pin,
            effort_pin: options.effort_pin,
            discovery: facts.model_discovery,
            context_cap: options.context_cap,
            advisor: options.advisor,
            executable_setting: !facts.executable.default.is_empty(),
            one_shot: a.one_shot().is_some(),
            activity: facts.activity,
            keeps_conversations: a.keeper().is_some(),
        },
        activity_effort: activity_effort.map(String::from),
    }
}
