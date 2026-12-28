//! ratatui rendering of the TUI model (SPEC C6).
//!
//! Geometry comes exclusively from [`Model::regions`], the same regions the
//! model hit-tests mouse clicks against, so what the user sees is exactly
//! what is clickable. This module draws; it never changes state.

use crate::diff::ChangeReason;
use crate::format::{human, human_signed};
use crate::picker::PickerState;
use crate::share::ShareChangeReason;
use crate::tui::model::{
    Action, Confirm, HELP_LINES, MENU_ITEMS, Model, OptionRow, OptionsState, PlanOutcome,
    PlanSection, Regions, Screen, SourceMode, WorkPhase, option_text_column,
};
use crate::tui::theme;
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};

use self::common::*;
use self::flow::*;
use self::forms::*;

mod common;
mod flow;
mod forms;

/// Draw one frame of `model`.
pub fn draw(model: &Model, frame: &mut Frame<'_>) {
    let area = frame.area();
    let width = area.width;
    let height = area.height;
    let regions = model.regions();

    // Paint a unified graphite canvas behind every screen.
    frame.render_widget(Block::new().style(theme::BASE), area);
    draw_header(model, frame, width);

    match model.screen() {
        Screen::Main => draw_main(model, frame, &regions, width, height),
        Screen::Source => draw_source(model, frame, &regions, width),
        Screen::Profiles => draw_profiles(model, frame, &regions, width),
        Screen::Target | Screen::Prefix => draw_input_form(model, frame, &regions, width),
        Screen::Options => draw_options(model, frame, &regions, width),
        Screen::Working => draw_working(model, frame, width, height),
        Screen::Plan => draw_plan(model, frame, &regions, width, height),
        Screen::Result => draw_result(model, frame, width, height),
        Screen::CompletionPrompt => draw_completion_prompt(frame, width),
        Screen::Cleanup => draw_cleanup(model, frame, width, height),
        Screen::Help => draw_help(model, frame, width, height),
        Screen::ShareFolder => draw_share_folder(model, frame, &regions, width),
        Screen::ShareTree => draw_share_tree(model, frame, &regions, width),
        Screen::ShareStatus => draw_share_status(model, frame, width, height),
        Screen::VerifyResult => draw_verify_result(model, frame, width, height),
        Screen::Error => draw_error(model, frame, width, height),
    }

    draw_buttons(model, frame, &regions);
    draw_status(model, frame, width, height);

    if let Some(confirm) = model.confirm() {
        draw_confirm(confirm, frame, &regions);
    }
    if let Some(picker) = model.picker() {
        draw_picker(picker, model.picker_visible_rows(), frame, width, height);
    }
}
