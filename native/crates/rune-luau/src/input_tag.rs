use std::cell::RefCell;
use std::rc::Rc;

use rune::Tx;

#[derive(Clone)]
enum Whose {
    Agent(Rc<str>),
    Person,
}

thread_local! {
    static CURRENT: RefCell<Option<Whose>> = const { RefCell::new(None) };
}

pub fn current() -> Option<Rc<str>> {
    CURRENT.with_borrow(|whose| match whose {
        Some(Whose::Agent(tag)) => Some(tag.clone()),
        Some(Whose::Person) | None => None,
    })
}

pub fn persons_press() -> bool {
    CURRENT.with_borrow(|whose| matches!(whose, Some(Whose::Person)))
}

#[must_use]
pub struct Scope(Option<Whose>);

fn enter(whose: Option<Whose>) -> Scope {
    Scope(CURRENT.replace(whose))
}

pub fn scope(tag: Option<Rc<str>>) -> Scope {
    enter(tag.map(Whose::Agent))
}

fn agent_of(tx: &Tx) -> Option<Rc<str>> {
    tx.input_tag().map(Rc::from).or_else(current)
}

pub fn of(tx: &Tx) -> Scope {
    scope(agent_of(tx))
}

pub(crate) fn of_press(tx: &Tx) -> Scope {
    enter(Some(agent_of(tx).map_or(Whose::Person, Whose::Agent)))
}

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0.take());
    }
}
