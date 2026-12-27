use attn_garden::garden::{CheckReport, CheckTally, CheckVerdict};
use attn_protocol::{
    SeedCheck, SeedCheckEvidence, SeedCheckReport, SeedCheckTally, SeedCheckVerdict,
};

use crate::garden::parties::Parties;
use crate::garden::read::GardenRead;

fn said(text: &str) -> Option<String> {
    Some(text.to_string()).filter(|text| !text.is_empty())
}

impl GardenRead {
    pub fn checks(&self, id: &str) -> Option<Vec<SeedCheck>> {
        let effective = self.plots().effective_checks(id);
        let wire = effective.into_iter().map(|check| SeedCheck {
            state: check.result.state().as_str().into(),
            report: check
                .result
                .report
                .map(|report| report_wire(&self.parties, report)),
            verdict: check
                .result
                .verdict
                .map(|verdict| verdict_wire(&self.parties, &verdict)),
            from: said(&check.from),
            id: check.check.id,
            text: check.check.text,
            removed: check.check.removed,
        });
        Some(wire.collect::<Vec<_>>()).filter(|checks| !checks.is_empty())
    }
}

pub fn tally_wire(tally: CheckTally) -> Option<SeedCheckTally> {
    (tally.total > 0).then_some(SeedCheckTally {
        total: tally.total as i64,
        reported: tally.reported as i64,
        confirmed: tally.confirmed as i64,
        rejected: tally.rejected as i64,
    })
}

fn report_wire(parties: &Parties, report: CheckReport) -> SeedCheckReport {
    let evidence = report.evidence.into_iter().map(|evidence| {
        let observed = !evidence.modified_at.is_empty();
        SeedCheckEvidence {
            file: said(&evidence.file),
            url: said(&evidence.url),
            size: observed.then_some(evidence.size),
            modified_at: said(&evidence.modified_at),
            changed_since_report: None,
        }
    });
    SeedCheckReport {
        evidence: evidence.collect(),
        by: parties.actor(report.by.as_ref()),
        commit: said(&report.commit),
        detail: report.detail.then_some(true),
        summary: report.summary,
        at: report.at,
    }
}

fn verdict_wire(parties: &Parties, verdict: &CheckVerdict) -> SeedCheckVerdict {
    SeedCheckVerdict {
        confirmed: verdict.confirmed,
        reason: said(&verdict.reason),
        by: parties.actor(verdict.by.as_ref()),
        at: verdict.at.clone(),
    }
}
