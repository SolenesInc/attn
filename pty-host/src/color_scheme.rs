#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    Dark,
    Light,
}

impl ColorScheme {
    pub fn of_background(rgb: u32) -> Self {
        let [_, red, green, blue] = rgb.to_be_bytes();
        let channel = |value: u8| {
            let linear = f64::from(value) / 255.0;
            if linear <= 0.039_28 {
                linear / 12.92
            } else {
                ((linear + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = 0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue);
        if luminance >= 0.5 {
            Self::Light
        } else {
            Self::Dark
        }
    }

    pub fn report(self) -> &'static [u8] {
        match self {
            Self::Dark => b"\x1b[?997;1n",
            Self::Light => b"\x1b[?997;2n",
        }
    }
}
