use rune::{App, AppSpec, Env, Runtime};

const FRAME: f64 = 1.0 / 60.0;

pub struct EmbedFrame {
    pub drew: bool,
    pub animating: bool,
    pub wake_after_secs: Option<f64>,
    pub cpu_us: u64,
}

/// `rune::embed::LayerHost` without a surface: each frame is a sixtieth of a second.
pub struct LayerHost<S: 'static> {
    rt: Runtime<S>,
}

impl<S: 'static> LayerHost<S> {
    pub fn new(spec: AppSpec<S>, state: S, size: (f32, f32)) -> LayerHost<S> {
        LayerHost {
            rt: App::new(spec)
                .init(move || state)
                .headless_runtime(size, Env::new(true, 1.0)),
        }
    }

    pub fn runtime(&self) -> &Runtime<S> {
        &self.rt
    }

    pub fn runtime_mut(&mut self) -> &mut Runtime<S> {
        &mut self.rt
    }

    pub fn resize(&mut self, size: (f32, f32), scale: f32) {
        self.rt.set_viewport(size, scale);
    }

    pub fn frame(&mut self) -> EmbedFrame {
        let animating = self.rt.frame(FRAME);
        EmbedFrame {
            drew: true,
            animating,
            wake_after_secs: self.rt.wake_deadline(),
            cpu_us: 0,
        }
    }
}
