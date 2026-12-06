//! The settings page: theme, Soloist status, storage, account, about.

use iced::{
    Alignment, Color, Element, Font, Length,
    widget::{button, column, container, row, space, text, text_input},
};

use crate::theme::Colors;

const GITHUB_URL: &str = "https://github.com/waterbiscuit5/undercurrent";
const LICENSE_URL: &str = "https://github.com/waterbiscuit5/undercurrent/blob/main/LICENSE";

#[derive(Debug, Clone)]
pub enum Msg {
    /// true = always Harbor, false = match the desktop (Noctalia) when possible.
    SetHarbor(bool),
    SetOnClose(crate::setup::OnClose),
    DeviceNameInput(String),
    SaveDeviceName,
    RunSetup,
    ClearCache,
    CacheSize(u64),
    SignOut,
    CheckUpdates,
    OpenUrl(&'static str),
}

/// Everything the page shows, gathered by the app.
pub struct Info<'a> {
    pub harbor: bool,
    /// Where the desktop's colours would come from, if it has any.
    pub desktop_source: Option<&'a str>,
    pub soloist_running: bool,
    pub on_close: crate::setup::OnClose,
    pub soloist_linked: bool,
    pub soloist_expires: Option<chrono::NaiveDate>,
    pub account: Option<&'a str>,
    pub cache_bytes: Option<u64>,
    /// Result of the last "Check for updates".
    pub update_note: &'a str,
    /// This computer's name in Spotify's device list, and the edit box's text.
    pub device_name: &'a str,
    pub device_draft: &'a str,
}

fn bold() -> Font {
    Font { weight: iced::font::Weight::Bold, ..crate::UI_FONT }
}

/// A titled group of rows on a lifted card.
fn section<'a>(title: &'a str, rows: Vec<Element<'a, Msg>>, c: Colors) -> Element<'a, Msg> {
    let mut col = column![].spacing(14);
    for r in rows {
        col = col.push(r);
    }
    column![
        text(title).size(13).font(bold()).color(c.fg_dim),
        container(col).padding(18).width(Length::Fill).style(move |_| container::Style {
            background: Some(c.surface.into()),
            border: iced::Border { radius: 12.0.into(), width: 1.0, color: Color { a: 0.08, ..c.fg } },
            ..container::Style::default()
        }),
    ]
    .spacing(8)
    .into()
}

/// Label (+ optional explanation) on the left, controls on the right.
fn line<'a>(label: String, detail: Option<String>, right: Element<'a, Msg>, c: Colors) -> Element<'a, Msg> {
    let mut left = column![text(label).size(14)].spacing(3);
    if let Some(d) = detail {
        left = left.push(text(d).size(12).color(c.fg_dim));
    }
    row![left.width(Length::Fill), right].spacing(16).align_y(Alignment::Center).into()
}

fn btn<'a>(label: &'a str, msg: Option<Msg>, c: Colors) -> Element<'a, Msg> {
    button(text(label).size(13))
        .padding([7, 14])
        .style(move |_, st| {
            let hover = matches!(st, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Color { a: if hover { 0.16 } else { 0.09 }, ..c.fg }.into()),
                text_color: if matches!(st, button::Status::Disabled) { c.fg_dim } else { c.fg },
                border: iced::Border { radius: 16.0.into(), ..Default::default() },
                ..button::Style::default()
            }
        })
        .on_press_maybe(msg)
        .into()
}

/// Segmented switch: the chosen option is filled with the accent.
fn choice<'a>(options: impl IntoIterator<Item = (&'a str, bool, Msg)>, c: Colors) -> Element<'a, Msg> {
    let mut r = row![].spacing(4);
    for (label, on, msg) in options {
        r = r.push(
            button(text(label).size(13).color(if on { c.on_accent } else { c.fg }))
                .padding([7, 14])
                .style(move |_, st| {
                    let hover = matches!(st, button::Status::Hovered);
                    button::Style {
                        background: Some(if on {
                            c.accent
                        } else {
                            Color { a: if hover { 0.12 } else { 0.0 }, ..c.fg }
                        }
                        .into()),
                        border: iced::Border { radius: 14.0.into(), ..Default::default() },
                        ..button::Style::default()
                    }
                })
                .on_press(msg),
        );
    }
    container(r)
        .padding(3)
        .style(move |_| container::Style {
            background: Some(Color { a: 0.07, ..c.fg }.into()),
            border: iced::Border { radius: 17.0.into(), ..Default::default() },
            ..container::Style::default()
        })
        .into()
}

fn status<'a>(ok: bool, yes: &'a str, no: &'a str, c: Colors) -> Element<'a, Msg> {
    row![
        container(space()).width(8).height(8).style(move |_| container::Style {
            background: Some(if ok { c.accent } else { c.danger }.into()),
            border: iced::Border { radius: 4.0.into(), ..Default::default() },
            ..container::Style::default()
        }),
        text(if ok { yes } else { no }).size(13).color(c.fg_dim),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn size_label(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes / 1000),
        _ => format!("{:.0} MB", bytes as f64 / 1_000_000.0),
    }
}

pub fn view<'a>(i: Info<'a>, c: Colors) -> Element<'a, Msg> {
    let appearance = section(
        "APPEARANCE",
        vec![line(
            "Theme".into(),
            Some(match i.desktop_source {
                Some(src) => format!("Match your desktop (colors from {src}), or always use Harbor's navy and blue"),
                None => "Your desktop doesn't share a theme color, so Undercurrent uses Harbor's navy and blue".into(),
            }),
            choice([("Match my desktop", !i.harbor, Msg::SetHarbor(false)), ("Harbor", i.harbor, Msg::SetHarbor(true))], c),
            c,
        )],
        c,
    );

    let soloist = section(
        "PLAYBACK",
        vec![
            line(
                "Spotify Soloist".into(),
                Some(match i.soloist_expires {
                    Some(d) => format!(
                        "The player that makes the sound. This build works until {} (Soloist builds last 90 days)",
                        d.format("%-d %B %Y")
                    ),
                    None => "The player that makes the sound".into(),
                }),
                column![
                    status(i.soloist_running, "Running", "Not running", c),
                    status(i.soloist_linked, "Linked to your account", "Not linked", c),
                ]
                .spacing(4)
                .into(),
                c,
            ),
            line(
                "Device name".into(),
                Some("What this computer is called in Spotify's device list. Leave empty for the default".into()),
                {
                    let changed = i.device_draft.trim() != i.device_name;
                    row![
                        text_input("Undercurrent", i.device_draft)
                            .on_input(Msg::DeviceNameInput)
                            .on_submit_maybe(changed.then_some(Msg::SaveDeviceName))
                            .padding(7)
                            .size(13)
                            .width(220),
                        btn("Save", changed.then_some(Msg::SaveDeviceName), c),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .into()
                },
                c,
            ),
            {
                use crate::setup::OnClose;
                let o = i.on_close;
                line(
                    "When you close Undercurrent".into(),
                    Some(
                        match o {
                            OnClose::Pause => "The music pauses. Soloist stays ready in the background, so it plays the moment you open Undercurrent again",
                            OnClose::KeepPlaying => "The music keeps going. Control it from Spotify on your phone or another device",
                            OnClose::StopSoloist => "Soloist closes too, and only runs while Undercurrent is open: lightest, but it takes a few seconds to get ready each time",
                        }
                        .into(),
                    ),
                    choice(
                        [
                            ("Pause", o == OnClose::Pause, Msg::SetOnClose(OnClose::Pause)),
                            ("Keep playing", o == OnClose::KeepPlaying, Msg::SetOnClose(OnClose::KeepPlaying)),
                            ("Close Soloist too", o == OnClose::StopSoloist, Msg::SetOnClose(OnClose::StopSoloist)),
                        ],
                        c,
                    ),
                    c,
                )
            },
            line(
                "Setup".into(),
                Some("Go through the first-run steps again (Spotify app, Soloist, sign-in)".into()),
                btn("Run setup again", Some(Msg::RunSetup), c),
                c,
            ),
        ],
        c,
    );

    let storage = section(
        "STORAGE",
        vec![line(
            "Cover art cache".into(),
            Some(match i.cache_bytes {
                Some(b) => format!("{} on disk, so covers show instantly. Kept under 100 MB.", size_label(b)),
                None => "Measuring…".into(),
            }),
            btn("Clear", i.cache_bytes.is_some_and(|b| b > 0).then_some(Msg::ClearCache), c),
            c,
        )],
        c,
    );

    let account = section(
        "ACCOUNT",
        vec![line(
            match i.account {
                Some(name) => format!("Signed in as {name}"),
                None => "Not signed in".into(),
            },
            Some("Signing out forgets your Spotify login on this computer".into()),
            btn("Sign out", i.account.is_some().then_some(Msg::SignOut), c),
            c,
        )],
        c,
    );

    let mut about_rows = vec![
        line(
            format!("Undercurrent {}", crate::update::CURRENT),
            Some(if i.update_note.is_empty() { "A lightweight Spotify player".to_string() } else { i.update_note.to_string() }),
            btn("Check for updates", Some(Msg::CheckUpdates), c),
            c,
        ),
        line(
            "Source code".into(),
            Some("Open source under the MIT license".into()),
            row![btn("GitHub", Some(Msg::OpenUrl(GITHUB_URL)), c), btn("License", Some(Msg::OpenUrl(LICENSE_URL)), c)]
                .spacing(8)
                .into(),
            c,
        ),
    ];
    about_rows.push(text("Unofficial. Not made by, endorsed by or affiliated with Spotify.").size(12).color(c.fg_dim).into());
    let about = section("ABOUT", about_rows, c);

    column![appearance, soloist, storage, account, about].spacing(24).max_width(720).into()
}
