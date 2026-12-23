use std::sync::Arc;

use super::{Event, Filter};
use crate::BoxFuture;

type Apply<D> = Box<dyn Fn(Arc<D>, Arc<Event>) -> BoxFuture<()> + Send + Sync>;

/// What the app is told of which events. Each feature adds its own rules, and they run in the order they were added.
pub struct Rules<D>(Vec<(Filter, Apply<D>)>);

impl<D> Default for Rules<D> {
    fn default() -> Rules<D> {
        Rules(Vec::new())
    }
}

impl<D> Rules<D> {
    pub fn on<F: Future<Output = ()> + Send + 'static>(
        &mut self,
        filter: impl Into<Filter>,
        apply: impl Fn(Arc<D>, Arc<Event>) -> F + Send + Sync + 'static,
    ) {
        let apply: Apply<D> = Box::new(move |d, event| Box::pin(apply(d, event)));
        self.0.push((filter.into(), apply));
    }

    pub async fn apply(&self, d: &Arc<D>, event: &Arc<Event>) {
        for (filter, apply) in &self.0 {
            if filter.matches(&event.name) {
                apply(d.clone(), event.clone()).await;
            }
        }
    }
}
