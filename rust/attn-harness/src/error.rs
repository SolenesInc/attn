use std::error::Error as StdError;

pub type Error = Box<dyn StdError + Send + Sync>;

/// Go's errors.As and errors.Is: the first error of that type in the chain.
pub fn cause<'a, T: StdError + 'static>(err: &'a (dyn StdError + 'static)) -> Option<&'a T> {
    let mut chain = std::iter::successors(Some(err), |err: &&'a (dyn StdError + 'static)| {
        (*err).source()
    });
    chain.find_map(|err| err.downcast_ref::<T>())
}

macro_rules! errors {
    ($($(#[$meta:meta])* $name:ident = $text:literal;)*) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name;

        impl std::fmt::Display for $name {
            fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str($text)
            }
        }

        impl std::error::Error for $name {}
    )*};
}
pub(crate) use errors;
