//! The window: a thin gpui layer over [`Table`] and [`Scene`].
//!
//! [`IslesView`] keeps the table, the latest [`Snapshot`] (read again after
//! every change), the spot under the mouse and the board's bounds. It paints
//! the scene on a canvas, turns clicks into [`Table::click`] and buttons
//! into [`Table::command`], and moves the bots on a timer so a human can
//! follow them.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClickEvent, Context, Div, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Render,
    SharedString, Stateful, Task, TextAlign, TextRun, Window, canvas, div, point, prelude::*, px,
    quad, rgb, rgba, size,
};
use isles::{Bundle, Offer, Phase, PlayerId, Resource, SeatKind};
use relvar::StorageEngine;

use crate::geometry::{Layout, Pt, Spot};
use crate::moves::BuildMode;
use crate::palette;
use crate::scene::{Paint, Scene, Shape};
use crate::table::{Command, LineKind, Screen, Snapshot, Table, Toast, TradeNews, shortcut};
use crate::text;
use crate::trade::{Draft, Side, Trading};

/// The side panel's width in pixels.
pub const PANEL_WIDTH: f32 = 480.0;

/// How many log lines the panel shows.
pub const LOG_SHOWN: usize = 22;

/// Where each trade idea's row was last painted, by its index.
/// Where the offer picker's parts were last painted, for tests and tooling:
/// each trade idea's row and the *Send* row.
#[derive(Clone, Default)]
struct Marks {
    ideas: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    send: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl Marks {
    fn clear(&self) {
        self.ideas.borrow_mut().clear();
        self.send.borrow_mut().take();
    }
}

/// The game window's root view.
pub struct IslesView<E: StorageEngine + 'static> {
    table: Table<E>,
    snapshot: Option<Snapshot>,
    hover: Option<Spot>,
    board: Rc<Cell<Option<Bounds<Pixels>>>>,
    marks: Marks,
    bot_task: Option<Task<()>>,
    failure: Option<String>,
    overlay_hidden: bool,
    focus: FocusHandle,
}

impl<E: StorageEngine + 'static> Focusable for IslesView<E> {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<E: StorageEngine + 'static> IslesView<E> {
    /// A view of `table`; bots start moving at once.
    pub fn new(table: Table<E>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            table,
            snapshot: None,
            hover: None,
            board: Rc::new(Cell::new(None)),
            marks: Marks::default(),
            bot_task: None,
            failure: None,
            overlay_hidden: false,
            focus: cx.focus_handle(),
        };
        view.refresh(cx);
        view
    }

    /// The table.
    #[must_use]
    pub const fn table(&self) -> &Table<E> {
        &self.table
    }

    /// What the window shows now.
    #[must_use]
    pub const fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// The engine fault that stopped the game, if one did.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Where the board was last painted, in window pixels.
    #[must_use]
    pub fn board_bounds(&self) -> Option<Bounds<Pixels>> {
        self.board.get()
    }

    /// The layout of the board as last painted.
    #[must_use]
    pub fn layout(&self) -> Option<Layout> {
        let bounds = self.board.get()?;
        let snapshot = self.snapshot.as_ref()?;
        Some(Layout::fit(
            &snapshot.geometry,
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ))
    }

    /// Where `spot` is drawn, in window pixels (for tests and tooling).
    #[must_use]
    pub fn spot_position(&self, spot: Spot) -> Option<gpui::Point<Pixels>> {
        let bounds = self.board.get()?;
        let snapshot = self.snapshot.as_ref()?;
        let layout = self.layout()?;
        let g = &snapshot.geometry;
        let p = match spot {
            Spot::Corner(v) => layout.corner(g, v)?,
            Spot::Side(e) => {
                let (a, b) = layout.side_ends(g, e)?;
                a.lerp(b, 0.5)
            }
            Spot::Hex(t) => layout.hex_centre(g, t)?,
        };
        Some(point(bounds.origin.x + px(p.x), bounds.origin.y + px(p.y)))
    }

    /// The middle of trade idea `i`'s row as last painted, in window pixels
    /// (for tests and tooling), if the offer picker shows it.
    #[must_use]
    pub fn idea_position(&self, i: usize) -> Option<gpui::Point<Pixels>> {
        self.marks.ideas.borrow().get(&i).map(Bounds::center)
    }

    /// The offer picker's *Send* row (the button and *Put away*) as last
    /// painted, in window pixels (for tests and tooling), if it is shown.
    #[must_use]
    pub fn send_bounds(&self) -> Option<Bounds<Pixels>> {
        *self.marks.send.borrow()
    }

    /// Reads the snapshot again, redraws and, if a bot is due, starts its timer.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.table.snapshot() {
            Ok(s) => self.snapshot = Some(s),
            Err(e) => self.failure = Some(format!("{e:#}")),
        }
        cx.notify();
        self.schedule_bot(cx);
    }

    fn schedule_bot(&mut self, cx: &Context<Self>) {
        if self.bot_task.is_some() || self.failure.is_some() {
            return;
        }
        if !matches!(self.table.bot_due(), Ok(Some(_))) {
            return;
        }
        let delay = self.table.options().bot_delay;
        self.bot_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |view, cx| {
                view.bot_task = None;
                view.step_bot(cx);
            });
        }));
    }

    /// Plays one bot move now (the timer calls this).
    pub fn step_bot(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.table.step_bot() {
            self.failure = Some(format!("{e:#}"));
        }
        self.refresh(cx);
    }

    /// Carries out a button's command.
    pub fn command(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Err(e) = self.table.command(command) {
            self.failure = Some(format!("{e:#}"));
        }
        self.refresh(cx);
    }

    /// Handles a key press (see [`shortcut`]).
    pub fn key(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(command) = self.snapshot.as_ref().and_then(|s| shortcut(key, s)) {
            self.command(command, cx);
        }
    }

    fn local(&self, position: gpui::Point<Pixels>) -> Option<(Pt, Layout)> {
        let bounds = self.board.get()?;
        let layout = self.layout()?;
        Some((
            Pt::new(
                f32::from(position.x - bounds.origin.x),
                f32::from(position.y - bounds.origin.y),
            ),
            layout,
        ))
    }

    fn spot_at(&self, position: gpui::Point<Pixels>) -> Option<Spot> {
        let (p, layout) = self.local(position)?;
        let snapshot = self.snapshot.as_ref()?;
        layout.hit(&snapshot.geometry, p, &snapshot.clickable)
    }

    fn board_click(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(spot) = self.spot_at(event.position) else {
            return;
        };
        if let Err(e) = self.table.click(spot) {
            self.failure = Some(format!("{e:#}"));
        }
        self.hover = None;
        self.refresh(cx);
    }

    fn board_hover(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let spot = self.spot_at(event.position);
        if spot != self.hover {
            self.hover = spot;
            cx.notify();
        }
    }
}

// ---- painting the board ----------------------------------------------------

fn colour(paint: Paint) -> gpui::Rgba {
    rgba(paint.rgba())
}

fn at(bounds: Bounds<Pixels>, p: Pt) -> gpui::Point<Pixels> {
    point(bounds.origin.x + px(p.x), bounds.origin.y + px(p.y))
}

fn paint_scene(scene: &Scene, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    for shape in &scene.shapes {
        match shape {
            Shape::Polygon {
                points,
                fill,
                outline,
                ..
            } => {
                let corners: Vec<_> = points.iter().map(|p| at(bounds, *p)).collect();
                if corners.len() < 3 {
                    continue;
                }
                if let Some(fill) = fill {
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&corners, true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour(*fill));
                    }
                }
                if let Some((paint, width)) = outline {
                    let mut path = PathBuilder::stroke(px(*width));
                    path.add_polygon(&corners, true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour(*paint));
                    }
                }
            }
            Shape::Line {
                from,
                to,
                width,
                paint,
                ..
            } => {
                let mut path = PathBuilder::stroke(px(*width));
                path.move_to(at(bounds, *from));
                path.line_to(at(bounds, *to));
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour(*paint));
                }
            }
            Shape::Circle {
                centre,
                radius,
                fill,
                outline,
                ..
            } => paint_circle(bounds, *centre, *radius, *fill, *outline, window),
            Shape::Text {
                at: centre,
                text,
                size: font_size,
                paint,
                bold,
                ..
            } => {
                let text = Label {
                    text,
                    size: *font_size,
                    paint: *paint,
                    bold: *bold,
                };
                paint_text(bounds, *centre, &text, window, cx);
            }
        }
    }
}

/// A disc with an optional ring.
fn paint_circle(
    bounds: Bounds<Pixels>,
    centre: Pt,
    radius: f32,
    fill: Paint,
    outline: Option<(Paint, f32)>,
    window: &mut Window,
) {
    let r = px(radius);
    let (border, border_paint) =
        outline.map_or((px(0.0), Paint::faded(0, 0.0)), |(p, w)| (px(w), p));
    window.paint_quad(quad(
        Bounds {
            origin: at(bounds, Pt::new(centre.x - radius, centre.y - radius)),
            size: size(r * 2.0, r * 2.0),
        },
        r,
        colour(fill),
        border,
        colour(border_paint),
        gpui::BorderStyle::Solid,
    ));
}

/// The look of a line of text on the board.
struct Label<'a> {
    text: &'a str,
    size: f32,
    paint: Paint,
    bold: bool,
}

/// A line of text centred on `centre`.
fn paint_text(
    bounds: Bounds<Pixels>,
    centre: Pt,
    label: &Label,
    window: &mut Window,
    cx: &mut App,
) {
    let mut font = window.text_style().font();
    if label.bold {
        font.weight = FontWeight::BOLD;
    }
    let text = SharedString::from(label.text.to_string());
    let run = TextRun {
        len: text.len(),
        font,
        color: colour(label.paint).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, px(label.size), &[run], None);
    let origin = at(
        bounds,
        Pt::new(
            centre.x - f32::from(line.width) / 2.0,
            label.size.mul_add(-0.6, centre.y),
        ),
    );
    let _ = line.paint(
        origin,
        px(label.size * 1.2),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// The dark veil behind an overlay card.
fn shade() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0b_0e_13_e0))
}

// ---- the panel ----------------------------------------------------------------

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded(px(8.0))
        .bg(rgb(palette::CARD))
}

fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(palette::MUTED))
        .child(text.into())
}

fn dot(p: PlayerId) -> Div {
    div()
        .size(px(12.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(palette::OUTLINE))
        .bg(rgb(palette::player(p)))
}

fn chip(r: Resource, label: impl Into<SharedString>) -> Div {
    div()
        .px_2()
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(rgb(palette::resource(r)))
        .text_color(rgb(palette::on_resource(r)))
        .text_sm()
        .child(label.into())
}

fn row() -> Div {
    div().flex().flex_row().flex_wrap().gap_1().items_center()
}

impl<E: StorageEngine + 'static> IslesView<E> {
    fn button(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        selected: bool,
        command: Command,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id: SharedString = id.into();
        let (bg, fg) = match (enabled, selected) {
            (_, true) => (palette::ACCENT, palette::ON_ACCENT),
            (true, false) => (palette::BUTTON, palette::TEXT),
            (false, false) => (palette::DISABLED, palette::MUTED),
        };
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded(px(6.0))
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .text_sm()
            .child(label.into())
            .when(enabled, |b| {
                b.cursor_pointer()
                    .hover(|s| {
                        s.bg(rgb(if selected {
                            palette::ACCENT
                        } else {
                            palette::BUTTON_HOVER
                        }))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.command(command.clone(), cx);
                    }))
            })
    }

    fn header(s: &Snapshot) -> Div {
        let whose = s.name(s.current);
        let phase = if s.phase == Phase::Over {
            "game over".to_string()
        } else {
            format!("turn {} · {} · {whose} to play", s.turn, s.phase)
        };
        let mut title = row().justify_between().child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette::ACCENT))
                .child("TUPLE ISLES"),
        );
        if let Some(seed) = s.seed {
            title = title.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette::MUTED))
                    .child(format!("seed {seed}")),
            );
        }
        let mut header = card().child(title).child(
            row()
                .gap_2()
                .child(dot(s.current))
                .child(div().text_sm().child(phase)),
        );
        if let Some(dir) = &s.saved_in {
            header = header.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette::MUTED))
                    .child(format!("saved in {dir} (every move is durable)")),
            );
        }
        header
    }

    fn prompt(s: &Snapshot) -> Div {
        let mut dice = row().gap_2().child(heading("DICE"));
        match s.dice {
            Some((a, b)) => {
                for d in [a, b] {
                    dice = dice.child(
                        div()
                            .size(px(26.0))
                            .rounded(px(5.0))
                            .bg(rgb(palette::TOKEN))
                            .text_color(rgb(palette::TOKEN_TEXT))
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(d.to_string()),
                    );
                }
                dice = dice.child(div().text_sm().child(format!("= {}", a + b)));
            }
            None => {
                dice = dice.child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette::MUTED))
                        .child(text::dice(None)),
                );
            }
        }
        let mut prompt = card().child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(if s.actor.is_some() {
                    palette::HIGHLIGHT
                } else {
                    palette::TEXT
                }))
                .child(s.hint.clone()),
        );
        if let Some(status) = &s.status {
            prompt = prompt.child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::ERROR))
                    .child(status.clone()),
            );
        }
        prompt.child(dice)
    }

    fn actions(s: &Snapshot, rows: &Marks, cx: &Context<Self>) -> Option<Div> {
        s.actor?;
        let m = &s.moves;
        let picks = &s.picks;
        let any = m.roll
            || m.end_turn
            || s.phase == Phase::Main
            || !m.discards.is_empty()
            || picks.raid.is_some()
            || !s.other.is_empty()
            || m.warden
            || m.surveyor
            || !m.bounties.is_empty()
            || !m.decrees.is_empty()
            || m.accept
            || m.decline;
        if !any {
            return None;
        }
        let mut actions = card().child(heading("YOUR MOVE"));
        if let Some(offer) = s.offer.filter(|_| m.accept || m.decline) {
            actions = actions.child(Self::answer(s, &offer, cx));
        }
        // An open offer picker goes first, so its ideas, the offer and Send
        // fit on the screen without scrolling the panel.
        let picking = s.trading.as_ref().filter(|_| picks.offer.is_some());
        if let Some(trading) = picking {
            actions = actions.child(Self::offer_picker(s, trading, rows, cx));
        }
        actions = actions
            .child(Self::main_row(s, cx))
            .children(Self::charters(s, cx));
        if picks.bounty_open {
            actions = actions.child(Self::bounty_picker(s, cx));
        }
        if picks.decree_open {
            actions = actions.child(Self::decree_picker(s, cx));
        }
        if !m.bank.is_empty() || (s.phase == Phase::Main && s.hand.is_some()) {
            actions = actions.child(Self::bank(s, cx));
        }
        if let Some(trading) = s.trading.as_ref().filter(|_| picking.is_none()) {
            actions = actions.child(Self::offer_picker(s, trading, rows, cx));
        }
        if !m.discards.is_empty() {
            actions = actions.child(Self::discard(s, cx));
        }
        if let Some((_, victims)) = &picks.raid {
            actions = actions.child(Self::raid_picker(s, victims, cx));
        }
        if !s.other.is_empty() {
            actions = actions.child(Self::other_moves(s, cx));
        }
        if m.end_turn {
            actions = actions.child(row().child(Self::button(
                "end-turn",
                "End turn  [E]",
                true,
                true,
                Command::Play(isles::Action::EndTurn),
                cx,
            )));
        }
        Some(actions)
    }

    /// Rolling, building and buying a charter.
    fn main_row(s: &Snapshot, cx: &Context<Self>) -> Div {
        let m = &s.moves;
        let picks = &s.picks;
        let mut main = row();
        if m.roll {
            main = main.child(Self::button(
                "roll",
                "Roll the dice  [R]",
                true,
                true,
                Command::Play(isles::Action::Roll),
                cx,
            ));
        }
        if s.phase == Phase::Main {
            for mode in BuildMode::ALL {
                main = main.child(Self::button(
                    format!("build-{}", mode.name()),
                    format!(
                        "{} · {}  [{}]",
                        title(mode.name()),
                        text::cost(&mode.cost()),
                        key_of(mode)
                    ),
                    m.can_build(mode),
                    picks.mode == Some(mode),
                    Command::Build(mode),
                    cx,
                ));
            }
            main = main.child(Self::button(
                "buy-charter",
                format!("Charter · {}  [B]", text::cost(&isles::cost::CHARTER)),
                m.buy_charter,
                false,
                Command::Play(isles::Action::BuyCharter),
                cx,
            ));
        }
        main
    }

    /// The charters that may be played now.
    fn charters(s: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        let m = &s.moves;
        let picks = &s.picks;
        if !m.warden && !m.surveyor && m.bounties.is_empty() && m.decrees.is_empty() {
            return None;
        }
        let mut play = row().child(
            div()
                .text_sm()
                .text_color(rgb(palette::MUTED))
                .child("Play:"),
        );
        if m.warden {
            play = play.child(Self::button(
                "play-warden",
                "Warden  [W]",
                true,
                false,
                Command::Play(isles::Action::PlayWarden),
                cx,
            ));
        }
        if m.surveyor {
            play = play.child(Self::button(
                "play-surveyor",
                "Surveyor  [S]",
                true,
                false,
                Command::Play(isles::Action::PlaySurveyor),
                cx,
            ));
        }
        if !m.bounties.is_empty() {
            play = play.child(Self::button(
                "play-bounty",
                "Bounty…",
                true,
                picks.bounty_open,
                Command::ToggleBounty,
                cx,
            ));
        }
        if !m.decrees.is_empty() {
            play = play.child(Self::button(
                "play-decree",
                "Decree…",
                true,
                picks.decree_open,
                Command::ToggleDecree,
                cx,
            ));
        }
        Some(play)
    }

    /// The two resources a bounty takes from the bank.
    fn bounty_picker(s: &Snapshot, cx: &Context<Self>) -> Div {
        let (m, picks) = (&s.moves, &s.picks);
        let chosen: Vec<String> = picks.bounty.iter().map(|r| r.name().to_string()).collect();
        let mut picker = row().child(div().text_sm().child(format!(
            "Bounty: pick two ({})",
            if chosen.is_empty() {
                "none yet".to_string()
            } else {
                chosen.join(", ")
            }
        )));
        for r in Resource::ALL {
            picker = picker.child(Self::button(
                format!("bounty-{}", r.name()),
                text::title(r),
                m.bounty_allows(&picks.bounty, r),
                false,
                Command::BountyPick(r),
                cx,
            ));
        }
        picker
    }

    /// The resource a decree names.
    fn decree_picker(s: &Snapshot, cx: &Context<Self>) -> Div {
        let m = &s.moves;
        let mut picker = row().child(
            div()
                .text_sm()
                .child("Decree: everyone gives you all their"),
        );
        for r in Resource::ALL {
            picker = picker.child(Self::button(
                format!("decree-{}", r.name()),
                text::title(r),
                m.decrees.contains(&r),
                false,
                Command::Play(isles::Action::PlayDecree(r)),
                cx,
            ));
        }
        picker
    }

    /// Whom the storm raids, when several may be.
    fn raid_picker(s: &Snapshot, victims: &[PlayerId], cx: &Context<Self>) -> Div {
        let mut raid = row().child(div().text_sm().child("Raid whom?"));
        for (i, v) in victims.iter().enumerate() {
            raid = raid.child(Self::button(
                format!("raid-{v}"),
                format!("{}  [{}]", s.name(*v), i + 1),
                true,
                false,
                Command::Raid(*v),
                cx,
            ));
        }
        raid = raid.child(Self::button(
            "raid-cancel",
            "Another hex",
            true,
            false,
            Command::Cancel,
            cx,
        ));
        raid
    }

    /// Moves without a control of their own.
    fn other_moves(s: &Snapshot, cx: &Context<Self>) -> Div {
        let mut other = row();
        for (i, (label, action)) in s.other.iter().enumerate() {
            other = other.child(Self::button(
                format!("other-{i}"),
                label.clone(),
                true,
                false,
                Command::Play(action.clone()),
                cx,
            ));
        }
        other
    }

    /// The offer made to the player at the keyboard: its terms, and
    /// Accept (only if they can pay) and Decline.
    fn answer(s: &Snapshot, offer: &Offer, cx: &Context<Self>) -> Div {
        let m = &s.moves;
        let chips = |b: &Bundle| {
            let mut r = row();
            for (res, k) in b.iter() {
                r = r.child(chip(res, format!("{k} {}", res.name())));
            }
            r
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(palette::news(TradeNews::Offered)))
            .child(
                row().gap_2().child(dot(offer.proposer)).child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("{} offers you", s.name(offer.proposer))),
                ),
            )
            .child(chips(&offer.give))
            .child(div().text_sm().child("for your"))
            .child(chips(&offer.get));
        if !m.accept {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::ERROR))
                    .child("You cannot pay this, so you can only decline."),
            );
        }
        card.child(
            row()
                .child(Self::button(
                    "accept-offer",
                    "Accept  [Y]",
                    m.accept,
                    m.accept,
                    Command::Play(isles::Action::AcceptTrade),
                    cx,
                ))
                .child(Self::button(
                    "decline-offer",
                    "Decline  [N]",
                    m.decline,
                    !m.accept,
                    Command::Play(isles::Action::DeclineTrade),
                    cx,
                )),
        )
    }

    /// The button that opens the offer picker (or says why no offer may
    /// be made), and the picker itself.
    fn offer_picker(s: &Snapshot, trading: &Trading, rows: &Marks, cx: &Context<Self>) -> Div {
        let blocked = trading.blocked();
        let note = blocked.clone().unwrap_or_else(|| {
            let ideas = match trading.ideas.len() {
                0 => String::new(),
                1 => " · 1 trade idea".to_string(),
                n => format!(" · {n} trade ideas"),
            };
            format!(
                "{} of {} offers left this turn{ideas}",
                trading.left(),
                isles::cost::OFFERS_PER_TURN
            )
        });
        let toggle = row()
            .child(Self::button(
                "offer-trade",
                "Offer a trade…  [T]",
                blocked.is_none(),
                s.picks.offer.is_some(),
                Command::ToggleOffer,
                cx,
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(if blocked.is_some() {
                        palette::ERROR
                    } else {
                        palette::MUTED
                    }))
                    .child(note),
            );
        let mut picker = div().flex().flex_col().gap_1().child(toggle);
        if let Some(draft) = &s.picks.offer {
            picker = picker.child(Self::offer_draft(s, trading, draft, rows, cx));
        }
        picker
    }

    /// The offer being built: what it would do and Send, the trade
    /// assistant's ideas, whom to ask (with what the table knows of their
    /// hand), and what is given and asked.
    fn offer_draft(
        s: &Snapshot,
        trading: &Trading,
        draft: &Draft,
        rows: &Marks,
        cx: &Context<Self>,
    ) -> Div {
        let mut grid = div().flex().flex_col().gap_1().child(
            row()
                .text_xs()
                .text_color(rgb(palette::MUTED))
                .child(div().w(px(150.0)).child("resource (you hold)"))
                .child(div().w(px(120.0)).child("you give"))
                .child(div().w(px(120.0)).child("you ask for")),
        );
        for r in Resource::ALL {
            let mut line = row().child(
                div()
                    .w(px(150.0))
                    .child(chip(r, format!("{} ({})", r.name(), trading.hand[r]))),
            );
            for side in [Side::Give, Side::Get] {
                line = line.child(Self::stepper(trading, draft, side, r, cx));
            }
            grid = grid.child(line);
        }
        let ready = trading.offer(draft);
        let summary = format!(
            "Offer {} {} for {}",
            s.name(draft.with),
            text::bundle(&draft.give),
            text::bundle(&draft.get)
        );
        let mut send = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(summary));
        for note in &s.offer_preview {
            send = send.child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::tone(note.tone)))
                    .child(note.text.clone()),
            );
        }
        let cell = rows.send.clone();
        let marker = canvas(
            move |bounds, _, _| {
                cell.borrow_mut().replace(bounds);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        send = send.child(
            row()
                .relative()
                .child(marker)
                .child(Self::button(
                    "offer-send",
                    "Send the offer  [Enter]",
                    ready.is_ok(),
                    ready.is_ok(),
                    Command::OfferSend,
                    cx,
                ))
                .child(Self::button(
                    "offer-cancel",
                    "Put away",
                    true,
                    false,
                    Command::ToggleOffer,
                    cx,
                )),
        );
        // A reason the preview already gives (a partner who cannot pay) is
        // not repeated under the button.
        if let Some(reason) = ready
            .err()
            .filter(|r| !s.offer_preview.iter().any(|n| n.text == *r))
        {
            send = send.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette::MUTED))
                    .child(reason),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(palette::BUTTON))
            // The draft, its warnings and Send first, so they stay on the
            // screen in the smallest window; the ideas that fill it below.
            .child(send)
            .child(Self::trade_ideas(s, trading, draft, rows, cx))
            .child(Self::partners(trading, draft, cx))
            .child(grid)
    }

    /// The trade assistant's ideas: each fills the draft when clicked (or
    /// with its number key, or Tab for the next one).
    fn trade_ideas(
        s: &Snapshot,
        trading: &Trading,
        draft: &Draft,
        rows: &Marks,
        cx: &Context<Self>,
    ) -> Div {
        let mut ideas = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(heading(trading.ideas_heading()));
        if trading.ideas.is_empty() {
            return ideas.child(div().text_sm().text_color(rgb(palette::MUTED)).child(
                "No ideas now: no build is one or two cards away with cards to \
                         spare, or nobody the table knows of may hold what it lacks.",
            ));
        }
        let chosen = trading.idea_of(draft);
        for (i, idea) in trading.ideas.iter().enumerate() {
            let selected = chosen == Some(i);
            let cell = rows.ideas.clone();
            let marker = canvas(
                move |bounds, _, _| {
                    cell.borrow_mut().insert(i, bounds);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            ideas = ideas.child(
                div()
                    .id(SharedString::from(format!("idea-{i}")))
                    .relative()
                    .child(marker)
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_start()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if selected {
                        palette::ACCENT
                    } else {
                        palette::BUTTON
                    }))
                    .bg(rgb(if selected {
                        palette::BUTTON
                    } else {
                        palette::CARD
                    }))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(palette::BUTTON_HOVER)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.command(Command::OfferIdea(i), cx);
                    }))
                    .child(
                        div()
                            .w(px(18.0))
                            .flex_none()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette::ACCENT))
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                row().gap_2().child(dot(idea.with)).child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(idea.terms(&s.name(idea.with))),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(if idea.welcome {
                                        palette::MUTED
                                    } else {
                                        palette::ACCENT
                                    }))
                                    .child(idea.reason.clone()),
                            ),
                    ),
            );
        }
        ideas
    }

    /// Whom to ask: each other player with their card count, what the
    /// table knows of their hand, and whether they were asked this turn.
    fn partners(trading: &Trading, draft: &Draft, cx: &Context<Self>) -> Div {
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(heading("ASK  (what the whole table knows of each hand)"));
        for p in &trading.partners {
            let note = |text: String| {
                div()
                    .pl_2()
                    .text_xs()
                    .text_color(rgb(palette::MUTED))
                    .child(text)
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .child(row().child(Self::button(
                        format!("offer-to-{}", p.player),
                        format!(
                            "{} · {} card{}",
                            p.name,
                            p.cards,
                            if p.cards == 1 { "" } else { "s" }
                        ),
                        true,
                        draft.with == p.player,
                        Command::OfferTo(p.player),
                        cx,
                    )))
                    .child(note(p.knowledge_line()))
                    .children(p.turn_line().map(note)),
            );
        }
        list
    }

    /// `−`, the count and `+` for one resource on one side of an offer.
    fn stepper(
        trading: &Trading,
        draft: &Draft,
        side: Side,
        r: Resource,
        cx: &Context<Self>,
    ) -> Div {
        let tag = match side {
            Side::Give => "give",
            Side::Get => "get",
        };
        let count = draft.side(side)[r];
        row()
            .w(px(120.0))
            .flex_nowrap()
            .child(Self::button(
                format!("offer-{tag}-less-{}", r.name()),
                "−",
                count > 0,
                false,
                Command::OfferLess(side, r),
                cx,
            ))
            .child(
                div()
                    .w(px(22.0))
                    .flex()
                    .justify_center()
                    .font_weight(FontWeight::BOLD)
                    .child(count.to_string()),
            )
            .child(Self::button(
                format!("offer-{tag}-more-{}", r.name()),
                "+",
                trading.can_add(draft, side, r),
                false,
                Command::OfferMore(side, r),
                cx,
            ))
    }

    fn bank(s: &Snapshot, cx: &Context<Self>) -> Div {
        let m = &s.moves;
        let gives = m.bank_gives();
        let rates = s.hand.as_ref().map_or([4; 5], |h| h.rates);
        let mut give = row().child(
            div()
                .text_sm()
                .text_color(rgb(palette::MUTED))
                .child("Bank, give:"),
        );
        for r in Resource::ALL {
            give = give.child(Self::button(
                format!("bank-give-{}", r.name()),
                format!("{} {}", rates[r.index()], r.name()),
                gives.contains(&r),
                s.picks.bank_give == Some(r),
                Command::BankGive(r),
                cx,
            ));
        }
        let mut bank = div().flex().flex_col().gap_1().child(give);
        if let Some(g) = s.picks.bank_give {
            let mut get = row().child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::MUTED))
                    .child("for 1:"),
            );
            for r in Resource::ALL {
                if r != g {
                    get = get.child(Self::button(
                        format!("bank-get-{}", r.name()),
                        text::title(r),
                        m.bank.contains(&(g, r)),
                        false,
                        Command::BankGet(r),
                        cx,
                    ));
                }
            }
            bank = bank.child(get);
        }
        bank
    }

    fn discard(s: &Snapshot, cx: &Context<Self>) -> Div {
        let m = &s.moves;
        let owed = m.discard_size();
        let picked = s.picks.discard;
        let held = s.hand.as_ref().map_or_else(Default::default, |h| h.cards);
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().child(format!(
                "Discard {owed}: picked {} ({})",
                picked.total(),
                text::bundle(&picked)
            )));
        for r in Resource::ALL {
            if held[r] == 0 {
                continue;
            }
            list = list.child(
                row()
                    .child(chip(r, format!("{} {}/{}", r.name(), picked[r], held[r])))
                    .child(Self::button(
                        format!("discard-less-{}", r.name()),
                        "−",
                        picked[r] > 0,
                        false,
                        Command::DiscardUnpick(r),
                        cx,
                    ))
                    .child(Self::button(
                        format!("discard-more-{}", r.name()),
                        "+",
                        m.discard_allows(&picked, r),
                        false,
                        Command::DiscardPick(r),
                        cx,
                    )),
            );
        }
        list.child(
            row()
                .child(Self::button(
                    "discard-auto",
                    "Pick for me  [A]",
                    true,
                    false,
                    Command::DiscardAuto,
                    cx,
                ))
                .child(Self::button(
                    "discard",
                    format!("Discard {owed}  [Enter]"),
                    m.discards.contains(&picked),
                    true,
                    Command::DiscardConfirm,
                    cx,
                )),
        )
    }

    fn hand(s: &Snapshot) -> Div {
        let Some(hand) = &s.hand else {
            return card().child(heading("HAND")).child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::MUTED))
                    .child("Hands stay hidden until a player takes the keyboard."),
            );
        };
        let whose = s.name(hand.player);
        let label = if whose == "You" {
            "YOUR HAND".to_string()
        } else {
            format!("{}'S HAND", whose.to_uppercase())
        };
        let mut cards = row();
        for r in Resource::ALL {
            cards = cards.child(chip(r, format!("{} {}", hand.cards[r], r.name())));
        }
        let mut charters = div().flex().flex_col();
        if hand.charters.is_empty() {
            charters = charters.child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::MUTED))
                    .child("No charters."),
            );
        }
        for (kind, new) in &hand.charters {
            let note = if *new {
                " (new: playable next turn)"
            } else {
                ""
            };
            charters = charters.child(div().text_sm().child(format!(
                "{} — {}{note}",
                title(kind.name()),
                text::charter_effect(*kind)
            )));
        }
        let (o, c, w) = hand.pieces_left;
        let rates: Vec<String> = Resource::ALL
            .iter()
            .map(|r| format!("{} {}:1", r.name(), hand.rates[r.index()]))
            .collect();
        card()
            .child(heading(format!("{label} · {} cards", hand.cards.total())))
            .child(cards)
            .child(charters)
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette::MUTED))
                    .child(format!("left: {o} outposts, {c} citadels, {w} causeways")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette::MUTED))
                    .child(format!("bank rates: {}", rates.join(", "))),
            )
    }

    fn scores(s: &Snapshot) -> Div {
        let cell = |w: f32, text: String| div().w(px(w)).text_sm().child(text);
        let mut table = card().child(heading("SCORES")).child(
            row()
                .text_color(rgb(palette::MUTED))
                .child(div().w(px(150.0)).text_xs().child("player"))
                .child(div().w(px(36.0)).text_xs().child("VP"))
                .child(div().w(px(46.0)).text_xs().child("cards"))
                .child(div().w(px(56.0)).text_xs().child("charters"))
                .child(div().w(px(56.0)).text_xs().child("wardens"))
                .child(div().w(px(56.0)).text_xs().child("longest")),
        );
        for seat in &s.seats {
            let kind = if seat.kind == SeatKind::Bot {
                " (bot)"
            } else {
                ""
            };
            table = table.child(
                row()
                    .rounded(px(4.0))
                    .when(seat.current, |r| r.bg(rgb(palette::BUTTON)))
                    .child(
                        div()
                            .w(px(150.0))
                            .flex()
                            .gap_1()
                            .items_center()
                            .child(dot(seat.player))
                            .child(div().text_sm().child(format!("{}{kind}", seat.name))),
                    )
                    .child(cell(36.0, seat.points.clone()).font_weight(FontWeight::BOLD))
                    .child(cell(46.0, seat.cards.to_string()))
                    .child(cell(56.0, seat.charters.to_string()))
                    .child(cell(56.0, seat.wardens.to_string()))
                    .child(cell(56.0, seat.longest.to_string())),
            );
        }
        table = table.child(
            div()
                .text_xs()
                .text_color(rgb(palette::MUTED))
                .child("+ may hold hidden monuments · * includes monuments"),
        );
        for (award, holder) in &s.awards {
            let who = holder.map_or_else(|| "nobody".to_string(), |p| s.name(p));
            table = table.child(div().text_sm().child(format!(
                "{award} (2 VP, {}): {who}",
                text::award_rule(*award)
            )));
        }
        table.child(div().text_sm().child(format!(
            "Bank: {} · charter deck: {}",
            text::bundle(&s.bank),
            s.deck
        )))
    }

    fn log(s: &Snapshot) -> Div {
        let mut log = card().child(heading("LOG (newest first)"));
        for (line, player, kind) in s.log.iter().rev().take(LOG_SHOWN) {
            let bullet = player.map_or_else(|| div().size(px(12.0)), dot);
            log = log.child(
                row()
                    .flex_nowrap()
                    .items_start()
                    .gap_2()
                    .rounded(px(4.0))
                    .when(*kind == LineKind::Trade, |r| r.bg(rgb(palette::TRADE_BG)))
                    .child(div().pt(px(3.0)).child(bullet))
                    .child(
                        div()
                            .text_sm()
                            .when(*kind == LineKind::Turn, |d| {
                                d.font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette::ACCENT))
                            })
                            .when(*kind == LineKind::Trade, |d| {
                                d.text_color(rgb(palette::TRADE))
                            })
                            .child(line.clone()),
                    ),
            );
        }
        log
    }

    /// The latest trade news, over the top of the board.
    fn toast(toast: &Toast) -> Div {
        let colour = palette::news(toast.news);
        div()
            .absolute()
            .top(px(12.0))
            .left(px(12.0))
            .max_w(px(560.0))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(8.0))
            .border_2()
            .border_color(rgb(colour))
            .bg(rgba(0x1b_1f_27_e8))
            .child(dot(toast.player))
            .child(
                div()
                    .text_color(rgb(colour))
                    .font_weight(FontWeight::BOLD)
                    .child(toast.text.clone()),
            )
    }

    fn overlay(&self, s: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        if let Some(failure) = &self.failure {
            return Some(
                shade().child(
                    card()
                        .max_w(px(640.0))
                        .child(
                            div()
                                .text_lg()
                                .text_color(rgb(palette::ERROR))
                                .child("The game stopped"),
                        )
                        .child(div().text_sm().child(failure.clone())),
                ),
            );
        }
        match s.screen {
            Screen::Handover(p) => Some(Self::handover(s, p, cx)),
            Screen::Over(winner) if !self.overlay_hidden => Some(Self::game_over(s, winner, cx)),
            Screen::Over(_) | Screen::Board => None,
        }
    }

    /// "Pass to NAME": hides the board until the next player takes the
    /// keyboard.
    fn handover(s: &Snapshot, p: PlayerId, cx: &Context<Self>) -> Div {
        let name = s.name(p);
        // Offers and answers are public, so the hand-over may say why the
        // keyboard moves.
        let news = match s.offer {
            Some(o) if o.responder == p => Some((
                format!(
                    "{} offers {name} {} for {}.",
                    s.name(o.proposer),
                    text::bundle(&o.give),
                    text::bundle(&o.get)
                ),
                palette::news(TradeNews::Offered),
            )),
            _ => s
                .toast
                .as_ref()
                .map(|t| (format!("{}.", t.text), palette::news(t.news))),
        };
        shade().child(
            card()
                .items_center()
                .gap_3()
                .p_6()
                .child(dot(p).size(px(28.0)).rounded(px(14.0)))
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("Pass to {name}")),
                )
                .children(news.map(|(n, colour)| div().text_color(rgb(colour)).child(n)))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette::MUTED))
                        .child("Everyone else, look away: the next screen shows a hand."),
                )
                .child(Self::button(
                    "take-keyboard",
                    format!("I am {name}: show my move  [Space]"),
                    true,
                    true,
                    Command::TakeKeyboard,
                    cx,
                )),
        )
    }

    /// The winner and the final scores.
    fn game_over(s: &Snapshot, winner: Option<PlayerId>, cx: &Context<Self>) -> Div {
        let banner = match (winner, &s.banner) {
            (Some(_), Some(banner)) => banner.clone(),
            _ => format!("No winner after {} turns.", s.turn.saturating_sub(1)),
        };
        let mut card = card()
            .items_center()
            .gap_2()
            .p_6()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette::ACCENT))
                    .child(banner),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(palette::MUTED))
                    .child("Final scores (monuments revealed)"),
            );
        let mut rows: Vec<_> = s.seats.iter().collect();
        rows.sort_by_key(|r| {
            std::cmp::Reverse(
                r.points
                    .trim_end_matches(['*', '+'])
                    .parse::<u32>()
                    .unwrap_or(0),
            )
        });
        for seat in rows {
            card = card.child(
                row()
                    .gap_2()
                    .child(dot(seat.player))
                    .child(div().w(px(160.0)).child(seat.name.clone()))
                    .child(
                        div()
                            .w(px(60.0))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{} VP", seat.points)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette::MUTED))
                            .child(format!(
                                "{} outposts, {} citadels, longest causeway {}",
                                seat.buildings.0, seat.buildings.1, seat.longest
                            )),
                    ),
            );
        }
        if let Some(seed) = s.seed {
            card = card.child(div().text_sm().text_color(rgb(palette::MUTED)).child(format!(
                "This game's seed was {seed} (it chose the island, the charter deck and every roll)."
            )));
        }
        card = card.child(
            row()
                .gap_2()
                .child(
                    div()
                        .id("show-island")
                        .px_3()
                        .py_1()
                        .rounded(px(6.0))
                        .bg(rgb(palette::BUTTON))
                        .cursor_pointer()
                        .child("Show the island")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.overlay_hidden = true;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("quit")
                        .px_3()
                        .py_1()
                        .rounded(px(6.0))
                        .bg(rgb(palette::ACCENT))
                        .text_color(rgb(palette::ON_ACCENT))
                        .cursor_pointer()
                        .child("Quit")
                        .on_click(|_: &ClickEvent, _, cx: &mut App| cx.quit()),
                ),
        );
        shade().child(card)
    }
}

const fn key_of(mode: BuildMode) -> char {
    match mode {
        BuildMode::Causeway => '1',
        BuildMode::Outpost => '2',
        BuildMode::Citadel => '3',
    }
}

fn title(word: &str) -> String {
    text::sentence(word)
}

impl<E: StorageEngine + 'static> Render for IslesView<E> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                // A held key repeats; a repeat must not make a second move
                // (or take the keyboard at the hand-over it just caused).
                if !event.is_held {
                    this.key(&event.keystroke.key, cx);
                }
            }))
            .size_full()
            .relative()
            .flex()
            .flex_row()
            .bg(rgb(palette::SEA))
            .text_color(rgb(palette::TEXT));
        let Some(s) = self.snapshot.clone() else {
            let failure = self.failure.clone().unwrap_or_default();
            return root.child(div().p_6().text_color(rgb(palette::ERROR)).child(failure));
        };
        let scene_source = s.clone();
        let hover = self.hover;
        let bounds_cell = self.board.clone();
        let board = div()
            .id("board")
            .flex_1()
            .h_full()
            .child(
                canvas(
                    move |bounds, _, _| {
                        bounds_cell.set(Some(bounds));
                        Scene::draw(
                            &scene_source,
                            f32::from(bounds.size.width),
                            f32::from(bounds.size.height),
                            hover,
                        )
                    },
                    |bounds, scene, window, cx| paint_scene(&scene, bounds, window, cx),
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| this.board_click(event, cx)),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.board_hover(event, cx);
            }))
            .when(!s.clickable.is_empty() && self.hover.is_some(), |b| {
                b.cursor_pointer()
            })
            .relative()
            .children(s.toast.as_ref().map(Self::toast));
        let mut panel = div()
            .id("panel")
            .w(px(PANEL_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(rgb(palette::PANEL))
            .overflow_y_scroll()
            .child(Self::header(&s))
            .child(Self::prompt(&s));
        self.marks.clear();
        if let Some(actions) = Self::actions(&s, &self.marks, cx) {
            panel = panel.child(actions);
        }
        panel = panel
            .child(Self::hand(&s))
            .child(Self::scores(&s))
            .child(Self::log(&s));
        let overlay = self.overlay(&s, cx);
        root.child(board).child(panel).children(overlay)
    }
}
