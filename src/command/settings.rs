use swayward_config::{Config, Layout, Titlebar};
use swayward_ipc::command::LayoutOption;
use swayward_ipc::CommandOutcome;

use super::{failure, success, ClientColorClass};
use crate::swayward::State;

#[cfg(test)]
std::thread_local! {
    static GLOBAL_SETTING_EXECUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_global_setting_executions() {
    GLOBAL_SETTING_EXECUTIONS.set(0);
}

#[cfg(test)]
pub(crate) fn global_setting_executions() -> usize {
    GLOBAL_SETTING_EXECUTIONS.get()
}

pub(super) fn execute_global_setting(state: &mut State, option: &LayoutOption) -> CommandOutcome {
    // Sway invokes the handler once per criteria match
    // (`sway/sway/commands.c:305-326`), so a toggle read here flips once per
    // match. Count the calls so tests can check that.
    #[cfg(test)]
    GLOBAL_SETTING_EXECUTIONS.set(GLOBAL_SETTING_EXECUTIONS.get() + 1);

    if let LayoutOption::TitlebarFont { font, .. } = option {
        let description = pangocairo::pango::FontDescription::from_string(font);
        if description.family().is_none() {
            return failure("Invalid font family.");
        }
        if description.size() == 0 {
            return failure("Invalid font size.");
        }
    }

    // `config_update_font_height` arranges the root only when the height
    // changes (sway/config.c:951-958).
    let previous_font_height = matches!(option, LayoutOption::TitlebarFont { .. })
        .then(|| sway_font_height(&state.swayward.config.borrow().layout.titlebar.font));

    let applied = {
        let mut config = state.swayward.config.borrow_mut();
        apply_layout(&mut config.layout, option)
            .or_else(|| apply_titlebar(&mut config.layout, option))
            .or_else(|| apply_input(&mut config, option))
    };
    match applied {
        Some(Ok(())) => {}
        Some(Err(error)) => return failure(error),
        None => return failure(format!("unhandled global setting {option:?}")),
    }

    let config = state.swayward.config.clone();
    state.swayward.layout.update_config(&config.borrow());
    match option {
        // Both re-arrange each output's active workspace
        // (sway/commands/titlebar_padding.c:31-36,
        // sway/commands/titlebar_border_thickness.c:21-30).
        LayoutOption::TitlebarPadding { .. } | LayoutOption::TitlebarBorderThickness(_) => {
            for monitor in state.swayward.layout.monitors_mut() {
                monitor.active_workspace().tiling_mut().arrange_workspace();
            }
        }
        // sway/commands/smart_gaps.c:25, smart_borders.c:20,
        // hide_edge_borders.c:45.
        LayoutOption::SmartGaps(_)
        | LayoutOption::SmartBorders(_)
        | LayoutOption::HideEdgeBorders(_)
        | LayoutOption::HideEdgeBordersSmart(_) => {
            state.swayward.layout.arrange_sway_root();
        }
        LayoutOption::TitlebarFont { font, .. } => {
            if previous_font_height != Some(sway_font_height(font)) {
                state.swayward.layout.arrange_sway_root();
            }
        }
        _ => {}
    }
    state.swayward.queue_redraw_all();
    success()
}

/// Sway's `config->font_height`: the font's ascent plus descent in whole
/// pixels, from a context that does not round glyph positions
/// (`get_text_metrics`, sway/common/pango.c:125-137).
fn sway_font_height(font: &str) -> i32 {
    use pangocairo::pango::prelude::FontMapExt;
    use pangocairo::pango::{FontDescription, SCALE};

    let context = pangocairo::FontMap::default().create_context();
    context.set_round_glyph_positions(false);
    let metrics = context.metrics(Some(&FontDescription::from_string(font)), None);
    metrics.ascent() / SCALE + metrics.descent() / SCALE
}

/// One group's result: `None` when the setting belongs to another group.
type Applied = Option<Result<(), String>>;

/// Borders, gaps, focus wrapping and floating sizes in the config's `layout`
/// section.
fn apply_layout(layout: &mut Layout, option: &LayoutOption) -> Applied {
    match option {
        LayoutOption::FocusWrapping(value) => {
            layout.focus_wrapping = value.resolve(layout.focus_wrapping);
        }
        LayoutOption::ForceFocusWrapping(value) => {
            use swayward_config::FocusWrapping;

            layout.focus_wrapping = if value.resolve(layout.focus_wrapping == FocusWrapping::Force)
            {
                FocusWrapping::Force
            } else {
                FocusWrapping::Yes
            };
        }
        LayoutOption::HideEdgeBorders(value) => layout.hide_edge_borders = *value,
        LayoutOption::HideEdgeBordersSmart(value) => {
            layout.hide_edge_borders = swayward_config::HideEdgeBorders::None;
            layout.smart_borders = *value;
        }
        // The parser already resolves `toggle` to off, as sway's
        // parse_boolean(value, true) does (`sway/sway/commands/smart_borders.c:16`).
        LayoutOption::SmartBorders(value) => layout.smart_borders = *value,
        LayoutOption::SmartGaps(value) => layout.smart_gaps = value.resolve(layout.smart_gaps),
        LayoutOption::FloatingMinimumSize(width, height) => {
            layout.floating_minimum_size = swayward_config::layout::FloatingSize {
                width: *width,
                height: *height,
            };
        }
        LayoutOption::FloatingMaximumSize(width, height) => {
            layout.floating_maximum_size = swayward_config::layout::FloatingSize {
                width: *width,
                height: *height,
            };
        }
        LayoutOption::DefaultBorder { floating, border } => {
            let slot = if *floating {
                &mut layout.default_floating_border
            } else {
                &mut layout.default_border
            };
            // Sway keeps the previous width when the new value omits one
            // (`sway/sway/commands/default_border.c:22-24`).
            *slot = swayward_config::layout::SwayBorderDefault {
                style: border.style,
                width: border.width.or(slot.width),
            };
        }
        _ => return None,
    }
    Some(Ok(()))
}

/// Titlebar font, padding, border thickness, alignment and marks.
fn apply_titlebar(layout: &mut Layout, option: &LayoutOption) -> Applied {
    match option {
        LayoutOption::ShowMarks(value) => {
            layout.titlebar.show_marks = value.resolve(layout.titlebar.show_marks);
        }
        LayoutOption::TitleAlignment(value) => layout.titlebar.alignment = *value,
        LayoutOption::TitlebarFont { font, pango_markup } => {
            layout.titlebar.font = font.clone();
            layout.titlebar.pango_markup = *pango_markup;
        }
        LayoutOption::TitlebarPadding {
            horizontal,
            vertical,
        } => {
            let (horizontal, vertical) = (f64::from(*horizontal), f64::from(*vertical));
            if Titlebar::validate_padding(horizontal, vertical, layout.titlebar.border_thickness)
                .is_err()
            {
                return Some(Err("Invalid size specified".into()));
            }
            layout.titlebar.horizontal_padding = horizontal;
            layout.titlebar.vertical_padding = vertical;
        }
        LayoutOption::TitlebarBorderThickness(thickness) => {
            if f64::from(*thickness) > layout.titlebar.vertical_padding {
                return Some(Err("Invalid size specified".into()));
            }
            layout.titlebar.border_thickness = *thickness;
        }
        _ => return None,
    }
    Some(Ok(()))
}

/// Pointer, focus and window-activation behaviour outside `layout`.
fn apply_input(config: &mut Config, option: &LayoutOption) -> Applied {
    match option {
        LayoutOption::TilingDrag(value) => {
            config.input.tiling_drag = value.resolve(config.input.tiling_drag);
        }
        LayoutOption::TilingDragThreshold(value) => config.input.tiling_drag_threshold = *value,
        LayoutOption::ForceDisplayUrgencyHint(value) => {
            config.urgent_timeout_ms = swayward_config::UrgentTimeout(*value);
        }
        LayoutOption::FocusOnWindowActivation(value) => config.focus_on_window_activation = *value,
        LayoutOption::FocusFollowsMouse(mode) => {
            use swayward_config::input::{FocusFollowsMouse, FocusFollowsMouseMode};
            use swayward_ipc::command::FocusFollowsMouse as Requested;

            // Sway's FOLLOWS_NO is this field's absence. The KDL
            // form carries an optional max-scroll-amount that
            // sway's command has no argument for, so a mode change
            // keeps whatever threshold is already configured. It clears
            // outputs-only: sway's `yes` and `always` focus windows.
            let mode = match mode {
                Requested::No => None,
                Requested::Yes => Some(FocusFollowsMouseMode::Yes),
                Requested::Always => Some(FocusFollowsMouseMode::Always),
            };
            config.input.focus_follows_mouse = mode.map(|mode| FocusFollowsMouse {
                mode,
                outputs_only: false,
                max_scroll_amount: config
                    .input
                    .focus_follows_mouse
                    .and_then(|ffm| ffm.max_scroll_amount),
            });
        }
        LayoutOption::WorkspaceAutoBackAndForth(value) => {
            config.input.workspace_auto_back_and_forth =
                value.resolve(config.input.workspace_auto_back_and_forth);
        }
        LayoutOption::PopupDuringFullscreen(mode) => config.popup_during_fullscreen = *mode,
        LayoutOption::FloatingModifier { modifier, inverse } => {
            use swayward_config::input::{FloatingModifier, ModKey};

            // Sway keeps the modifier and the inverse bit as two
            // independent fields, and `none` is a value rather than a key
            // name. This is its own setting: mutating `mod_key` would move
            // every compositor binding as collateral.
            let modifier = match modifier {
                None => ModKey::None,
                // The parser has already refused the two lock modifiers,
                // which have no `ModKey`.
                Some(name) => match ModKey::try_from(*name) {
                    Ok(modifier) => modifier,
                    Err(name) => return Some(Err(format!("invalid Mod key: {name}"))),
                },
            };
            config.input.floating_modifier = Some(FloatingModifier {
                modifier,
                inverse: *inverse,
            });
        }
        LayoutOption::MouseWarping(mode) => config.input.mouse_warping = *mode,
        _ => return None,
    }
    Some(Ok(()))
}

/// `client.focused`, `client.unfocused` and friends: sway stores the
/// colours on the config and re-renders (`sway/sway/commands/client.c`).
pub(super) fn set_client_colors(
    state: &mut State,
    class: ClientColorClass,
    colors: swayward_ipc::command::ClientColors,
) {
    let colors = swayward_config::TitlebarColors {
        border_color: swayward_config::Color::from_rgba8_unpremul(
            colors.border[0],
            colors.border[1],
            colors.border[2],
            colors.border[3],
        ),
        background_color: swayward_config::Color::from_rgba8_unpremul(
            colors.background[0],
            colors.background[1],
            colors.background[2],
            colors.background[3],
        ),
        text_color: swayward_config::Color::from_rgba8_unpremul(
            colors.text[0],
            colors.text[1],
            colors.text[2],
            colors.text[3],
        ),
    };
    let mut config = state.swayward.config.borrow_mut();
    *config.layout.titlebar.colors_mut(class) = colors;
    state.swayward.layout.update_config(&config);
    drop(config);
    state.swayward.queue_redraw_all();
}

#[cfg(test)]
mod tests {
    use swayward_ipc::command::{
        Border, DefaultBorderStyle, FocusFollowsMouse, FocusWrapping, FocusWrappingArg,
        HideEdgeBorders, MouseWarping, PopupDuringFullscreen, SmartBorders, SmartGaps,
        SmartGapsArg, TitleAlignment, Toggle,
    };

    use super::*;

    /// Every LayoutOption is applied by exactly one group, so the
    /// unhandled-setting failure in execute_global_setting cannot be reached.
    #[test]
    fn every_setting_belongs_to_exactly_one_group() {
        let options = [
            LayoutOption::FocusWrapping(FocusWrappingArg::Set(FocusWrapping::Yes)),
            LayoutOption::ForceFocusWrapping(Toggle::Enable),
            LayoutOption::HideEdgeBorders(HideEdgeBorders::None),
            LayoutOption::SmartBorders(SmartBorders::On),
            LayoutOption::HideEdgeBordersSmart(SmartBorders::On),
            LayoutOption::SmartGaps(SmartGapsArg::Set(SmartGaps::On)),
            LayoutOption::ShowMarks(Toggle::Enable),
            LayoutOption::TitleAlignment(TitleAlignment::Left),
            LayoutOption::TilingDrag(Toggle::Enable),
            LayoutOption::TilingDragThreshold(9),
            LayoutOption::ForceDisplayUrgencyHint(500),
            LayoutOption::FocusOnWindowActivation(
                swayward_ipc::command::FocusOnWindowActivation::Smart,
            ),
            LayoutOption::FocusFollowsMouse(FocusFollowsMouse::Yes),
            LayoutOption::WorkspaceAutoBackAndForth(Toggle::Enable),
            LayoutOption::FloatingMinimumSize(1, 1),
            LayoutOption::FloatingMaximumSize(1, 1),
            LayoutOption::TitlebarFont {
                font: "monospace 10".into(),
                pango_markup: false,
            },
            LayoutOption::TitlebarPadding {
                horizontal: 5,
                vertical: 5,
            },
            LayoutOption::TitlebarBorderThickness(1),
            LayoutOption::MouseWarping(MouseWarping::Output),
            LayoutOption::PopupDuringFullscreen(PopupDuringFullscreen::Smart),
            LayoutOption::FloatingModifier {
                modifier: None,
                inverse: false,
            },
            LayoutOption::DefaultBorder {
                floating: false,
                border: Border {
                    style: DefaultBorderStyle::Pixel,
                    width: None,
                },
            },
        ];
        for option in &options {
            // A new variant must be listed here; this match makes the
            // compiler say so.
            match option {
                LayoutOption::FocusWrapping(_)
                | LayoutOption::ForceFocusWrapping(_)
                | LayoutOption::HideEdgeBorders(_)
                | LayoutOption::SmartBorders(_)
                | LayoutOption::HideEdgeBordersSmart(_)
                | LayoutOption::SmartGaps(_)
                | LayoutOption::ShowMarks(_)
                | LayoutOption::TitleAlignment(_)
                | LayoutOption::TilingDrag(_)
                | LayoutOption::TilingDragThreshold(_)
                | LayoutOption::ForceDisplayUrgencyHint(_)
                | LayoutOption::FocusOnWindowActivation(_)
                | LayoutOption::FocusFollowsMouse(_)
                | LayoutOption::WorkspaceAutoBackAndForth(_)
                | LayoutOption::FloatingMinimumSize(..)
                | LayoutOption::FloatingMaximumSize(..)
                | LayoutOption::TitlebarFont { .. }
                | LayoutOption::TitlebarPadding { .. }
                | LayoutOption::TitlebarBorderThickness(_)
                | LayoutOption::MouseWarping(_)
                | LayoutOption::PopupDuringFullscreen(_)
                | LayoutOption::FloatingModifier { .. }
                | LayoutOption::DefaultBorder { .. } => {}
            }
            let mut config = Config::default();
            let handled = [
                apply_layout(&mut config.layout, option).is_some(),
                apply_titlebar(&mut config.layout, option).is_some(),
                apply_input(&mut config, option).is_some(),
            ];
            assert_eq!(
                handled.iter().filter(|handled| **handled).count(),
                1,
                "{option:?}: {handled:?}"
            );
        }
    }
}
