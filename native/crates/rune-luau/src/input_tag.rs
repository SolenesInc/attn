use std::cell::RefCell;
use std::rc::Rc;

use rune::Tx;

thread_local! {
    static CURRENT: RefCell<Option<Rc<str>>> = const { RefCell::new(None) };
}

pub fn current() -> Option<Rc<str>> {
    CURRENT.with_borrow(Clone::clone)
}

#[must_use]
pub struct Scope(Option<Rc<str>>);

pub fn scope(tag: Option<Rc<str>>) -> Scope {
    Scope(CURRENT.replace(tag))
}

pub fn of(tx: &Tx) -> Scope {
    scope(tx.input_tag().map(Rc::from).or_else(current))
}

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0.take());
    }
}
