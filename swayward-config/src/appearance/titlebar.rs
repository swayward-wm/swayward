use std::str::FromStr;

use swayward_ipc::command::ClientColorClass;
// `title_align` is a sway command as well as a KDL setting, so the value is
// defined once in `swayward-ipc`.
pub use swayward_ipc::command::TitleAlignment;

use super::Color;
use crate::utils::{Flag, MergeWith};
use crate::FloatOrInt;

#[derive(Debug, Clone, PartialEq)]
pub struct Titlebar {
    pub font: String,
    pub pango_markup: bool,
    pub show_marks: bool,
    pub alignment: TitleAlignment,
    pub horizontal_padding: f64,
    pub vertical_padding: f64,
    pub border_thickness: u16,
    /// One entry per [`ClientColorClass`], in [`ClientColorClass::ALL`]
    /// order. Sway's `client.<class>` commands and the KDL children name the
    /// same five classes, so they are stored as one indexed set rather than
    /// five fields every reader has to match over.
    pub colors: [TitlebarColors; ClientColorClass::ALL.len()],
}

impl Titlebar {
    /// Validate the combined padding and border thickness after merging configuration.
    pub fn validate(&self) -> Result<(), &'static str> {
        Self::validate_padding(
            self.horizontal_padding,
            self.vertical_padding,
            self.border_thickness,
        )
    }

    /// Both padding dimensions must be at least as large as the border thickness.
    pub fn validate_padding(
        horizontal: f64,
        vertical: f64,
        border_thickness: u16,
    ) -> Result<(), &'static str> {
        if horizontal.min(vertical) < f64::from(border_thickness) {
            return Err("titlebar padding cannot be smaller than border thickness");
        }
        Ok(())
    }

    pub fn colors(&self, class: ClientColorClass) -> &TitlebarColors {
        &self.colors[class.index()]
    }

    pub fn colors_mut(&mut self, class: ClientColorClass) -> &mut TitlebarColors {
        &mut self.colors[class.index()]
    }
}

impl Default for Titlebar {
    fn default() -> Self {
        // sway/sway/config.c initializes these five client color fields.
        let focused = TitlebarColors {
            border_color: Color::from_rgba8_unpremul(0x4c, 0x78, 0x99, 0xff),
            background_color: Color::from_rgba8_unpremul(0x28, 0x55, 0x77, 0xff),
            text_color: Color::from_rgba8_unpremul(0xff, 0xff, 0xff, 0xff),
        };
        let focused_inactive = TitlebarColors {
            border_color: Color::from_rgba8_unpremul(0x33, 0x33, 0x33, 0xff),
            background_color: Color::from_rgba8_unpremul(0x5f, 0x67, 0x6a, 0xff),
            text_color: Color::from_rgba8_unpremul(0xff, 0xff, 0xff, 0xff),
        };
        let unfocused = TitlebarColors {
            border_color: Color::from_rgba8_unpremul(0x33, 0x33, 0x33, 0xff),
            background_color: Color::from_rgba8_unpremul(0x22, 0x22, 0x22, 0xff),
            text_color: Color::from_rgba8_unpremul(0x88, 0x88, 0x88, 0xff),
        };
        Self {
            font: "monospace 10".to_owned(),
            pango_markup: false,
            show_marks: true,
            alignment: TitleAlignment::Left,
            horizontal_padding: 5.,
            vertical_padding: 4.,
            border_thickness: 1,
            colors: [
                focused,
                focused_inactive,
                focused_inactive,
                unfocused,
                TitlebarColors {
                    border_color: Color::from_rgba8_unpremul(0x2f, 0x34, 0x3a, 0xff),
                    background_color: Color::from_rgba8_unpremul(0x90, 0, 0, 0xff),
                    text_color: Color::from_rgba8_unpremul(0xff, 0xff, 0xff, 0xff),
                },
            ],
        }
    }
}

/// The KDL spelling of a [`TitleAlignment`].
///
/// swayward's config has always read this value case-insensitively, so
/// `alignment "Right"` keeps loading. The sway `title_align` command stays
/// case-sensitive, because its handler compares with `strcmp`
/// (`sway/sway/commands/title_align.c:17-23`), and that is what
/// [`TitleAlignment`]'s own `FromStr` stands in for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigTitleAlignment(pub TitleAlignment);

impl FromStr for ConfigTitleAlignment {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        value.to_ascii_lowercase().parse().map(Self)
    }
}

impl MergeWith<TitlebarPart> for Titlebar {
    fn merge_with(&mut self, part: &TitlebarPart) {
        merge_clone!((self, part), font, pango_markup);
        if let Some(ConfigTitleAlignment(alignment)) = part.alignment {
            self.alignment = alignment;
        }
        merge!(
            (self, part),
            show_marks,
            horizontal_padding,
            vertical_padding,
        );
        merge_clone!((self, part), border_thickness);
        for (class, colors) in [
            (ClientColorClass::Focused, &part.focused),
            (ClientColorClass::FocusedInactive, &part.focused_inactive),
            (ClientColorClass::FocusedTabTitle, &part.focused_tab_title),
            (ClientColorClass::Unfocused, &part.unfocused),
            (ClientColorClass::Urgent, &part.urgent),
        ] {
            if let Some(colors) = colors {
                self.colors_mut(class).merge_with(colors);
            }
        }
    }
}

#[derive(knuffel::Decode, Debug, Default, Clone, PartialEq)]
pub struct TitlebarPart {
    #[knuffel(child, unwrap(argument, str))]
    pub font: Option<String>,
    #[knuffel(child, unwrap(argument))]
    pub pango_markup: Option<bool>,
    #[knuffel(child)]
    pub show_marks: Option<Flag>,
    #[knuffel(child, unwrap(argument, str))]
    pub alignment: Option<ConfigTitleAlignment>,
    #[knuffel(child, unwrap(argument))]
    pub horizontal_padding: Option<FloatOrInt<0, 65535>>,
    #[knuffel(child, unwrap(argument))]
    pub vertical_padding: Option<FloatOrInt<0, 65535>>,
    #[knuffel(child, unwrap(argument))]
    pub border_thickness: Option<u16>,
    #[knuffel(child)]
    pub focused: Option<TitlebarColorsPart>,
    #[knuffel(child)]
    pub focused_inactive: Option<TitlebarColorsPart>,
    #[knuffel(child)]
    pub focused_tab_title: Option<TitlebarColorsPart>,
    #[knuffel(child)]
    pub unfocused: Option<TitlebarColorsPart>,
    #[knuffel(child)]
    pub urgent: Option<TitlebarColorsPart>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitlebarColors {
    pub border_color: Color,
    pub background_color: Color,
    pub text_color: Color,
}

impl MergeWith<TitlebarColorsPart> for TitlebarColors {
    fn merge_with(&mut self, part: &TitlebarColorsPart) {
        merge_clone!((self, part), border_color, background_color, text_color);
    }
}

#[derive(knuffel::Decode, Debug, Default, Clone, Copy, PartialEq)]
pub struct TitlebarColorsPart {
    #[knuffel(child)]
    pub border_color: Option<Color>,
    #[knuffel(child)]
    pub background_color: Option<Color>,
    #[knuffel(child)]
    pub text_color: Option<Color>,
}
