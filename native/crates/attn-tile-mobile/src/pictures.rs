//! The pictures a screen draws with `ui.image`: the phone app reads each from the home into a file,
//! once for as long as the view shows, and the view decodes it at the size the screen draws it.

use std::collections::HashMap;
use std::rc::Rc;

use attn_tile::{Drawn, load_across_still};
use rune::{Image, ImageCache, Waker};

struct Load {
    /// The widest the screen drew it when it was last decoded, in points.
    w: f32,
    shown: Option<Image>,
    coming: Coming,
}

enum Coming {
    Asked,
    Decoding(Image),
    Settled,
}

#[derive(Default)]
pub struct Pictures {
    cache: Option<ImageCache>,
    pub scale: f32,
    followed: Option<u64>,
    loads: HashMap<String, Load>,
    asked: HashMap<String, String>,
    /// Where the phone app last saved each, which shows while the home is away.
    files: HashMap<String, String>,
    given: attn_tile::Pictures,
}

impl Pictures {
    pub fn new(scale: f32) -> Pictures {
        Pictures {
            scale,
            ..Pictures::default()
        }
    }

    pub fn start(&mut self, waker: Waker) {
        self.cache = Some(ImageCache::new(waker));
    }

    pub fn given(&self) -> &attn_tile::Pictures {
        &self.given
    }

    /// Takes what the screen draws now, once per `turn` of [`attn_tile::Scripts::pictures_drawn`],
    /// and gives back the pictures the phone app must read.
    pub fn follow(&mut self, turn: u64, drawn: impl FnOnce() -> Drawn) -> Vec<String> {
        if self.followed.replace(turn) == Some(turn) {
            return Vec::new();
        }
        let drawn = drawn();
        self.loads.retain(|src, _| drawn.contains_key(src));
        let mut wanted = Vec::new();
        for (src, w) in drawn {
            match self.loads.get_mut(&src) {
                None => {
                    let coming = Coming::Asked;
                    let load = Load {
                        w,
                        shown: None,
                        coming,
                    };
                    self.loads.insert(src.clone(), load);
                    wanted.push(src);
                }
                Some(load) if load.w < w => {
                    load.w = w;
                    if !matches!(load.coming, Coming::Asked) {
                        self.decode(&src);
                    }
                }
                Some(_) => {}
            }
        }
        self.give();
        wanted
    }

    pub fn ask(&mut self, id: &str, src: &str) {
        self.asked.insert(id.to_owned(), src.to_owned());
    }

    /// Takes the file the phone app saved a picture in, or none when the home refused it. With
    /// `away` the home did not answer. Says whether `id` was a picture's.
    pub fn answer(&mut self, id: &str, file: Option<&str>, away: bool) -> bool {
        let Some(src) = self.asked.remove(id) else {
            return false;
        };
        match file {
            Some(file) => drop(self.files.insert(src.clone(), file.to_owned())),
            None if !away => drop(self.files.remove(&src)),
            None => {}
        }
        self.decode(&src);
        self.give();
        true
    }

    fn decode(&mut self, src: &str) {
        let Some(load) = self.loads.get_mut(src) else {
            return;
        };
        let bytes = (self.files.get(src)).and_then(|file| std::fs::read(file).ok());
        load.coming = match (&self.cache, bytes) {
            (Some(cache), Some(bytes)) => {
                Coming::Decoding(load_across_still(cache, bytes, load.w, self.scale))
            }
            _ => Coming::Settled,
        };
    }

    /// Asks again for each picture the home did not give, now that it answers.
    pub fn ask_again(&mut self) {
        (self.loads)
            .retain(|_, load| load.shown.is_some() || !matches!(load.coming, Coming::Settled));
        self.followed = None;
    }

    /// Shows the pictures decoded since, and says whether there are any.
    pub fn settle(&mut self) -> bool {
        let mut settled = false;
        for load in self.loads.values_mut() {
            if let Coming::Decoding(image) = &load.coming
                && image.is_ready()
            {
                load.shown = image.error().is_none().then(|| image.clone());
                load.coming = Coming::Settled;
                settled = true;
            }
        }
        if settled {
            self.give();
        }
        settled
    }

    /// Lets go of every decoded picture while the view is hidden.
    pub fn let_go(&mut self) {
        self.loads.clear();
        self.asked.clear();
        self.followed = None;
        self.give();
    }

    fn give(&mut self) {
        let given = (self.loads.iter())
            .filter(|(_, load)| load.shown.is_some() || matches!(load.coming, Coming::Settled))
            .map(|(src, load)| (src.clone(), load.shown.clone()));
        self.given = Rc::new(given.collect());
    }

    #[cfg(test)]
    pub fn wait(&self) {
        for load in self.loads.values() {
            if let Coming::Decoding(image) = &load.coming {
                let _ = image.wait();
            }
        }
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        (self.given.values().flatten())
            .map(Image::decoded_bytes)
            .sum()
    }
}
