use attn_protocol::{ChatInstallResult, ChatProvider, ChatSignIn};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use crate::Error;

pub trait Accounts: Send + Sync {
    fn check_key<'a>(
        &'a self,
        _ctx: &'a CancelCtx,
        _setting: &'a str,
        _value: &'a str,
        _machine: &'a str,
    ) -> Option<BoxFuture<'a, Result<Option<String>, Error>>> {
        None
    }

    fn provider<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        refresh: bool,
    ) -> BoxFuture<'a, Result<ChatProvider, Error>>;

    fn sign_in<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<ChatSignIn, Error>>;

    fn sign_in_answer<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        flow: &'a str,
        answer: SignInAnswer,
    ) -> BoxFuture<'a, Result<ChatSignIn, Error>>;

    fn sign_out<'a>(
        &'a self,
        ctx: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Option<ChatSignIn>, Error>>;

    fn install<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        cancel: bool,
    ) -> BoxFuture<'a, Result<ChatInstallResult, Error>>;

    fn remove<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignInAnswer {
    pub exited: Option<bool>,
    pub cancel: bool,
}
