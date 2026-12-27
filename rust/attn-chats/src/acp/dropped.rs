use attn_harness::Error;
use attn_harness::chatlog::{Data, Input, Outcome};

use super::handler::Handler;
use crate::chat::PAGE_SIZE;

impl Handler {
    /// The words that went into the run a stop ended, which an agent that drops them at a stop has to be told again.
    pub(super) async fn steers_the_stop_dropped(&self) -> Result<Vec<Input>, Error> {
        let harness = self.chat.harness();
        if !harness.def().stop_drops_steers {
            return Ok(Vec::new());
        }
        let page = self.chat.log().page(0, PAGE_SIZE).await?;
        let is_full = page.entries.len() as i64 == PAGE_SIZE;
        let mut newest_first = Vec::new();
        let mut stopped = false;
        for entry in page.entries.iter().rev() {
            match &*entry.data {
                _ if entry.is_sent_alone() => {}
                Data::Notice(_) => {}
                Data::User(said) => newest_first.push(Input {
                    id: said.input.clone(),
                    text: said.text.clone(),
                    pictures: said.pictures.clone(),
                    ..Input::default()
                }),
                Data::Attn(said) => newest_first.push(Input {
                    id: said.input.clone(),
                    text: said.text.clone(),
                    ..Input::default()
                }),
                Data::End(_) if stopped => {
                    return self.without_the_runs_prompt(newest_first).await;
                }
                Data::End(end) => {
                    if end.outcome != Outcome::INTERRUPTED || end.harness != *harness.id() {
                        return Ok(Vec::new());
                    }
                    stopped = true;
                }
                _ if stopped => {}
                _ => return Ok(Vec::new()),
            }
        }
        if is_full {
            newest_first.reverse();
            return Ok(newest_first);
        }
        self.without_the_runs_prompt(newest_first).await
    }

    async fn without_the_runs_prompt(
        &self,
        mut newest_first: Vec<Input>,
    ) -> Result<Vec<Input>, Error> {
        let Some(prompt) = newest_first.pop() else {
            return Ok(Vec::new());
        };
        let carried = self.chat.log().carried_by(&prompt.id).await?;
        newest_first.reverse();
        newest_first.retain(|input| !carried.contains(&input.id));
        Ok(newest_first)
    }
}
