use crate::{
    display::{
        BTN_BG, BTN_HOVER, DISABLED_FG, DIVIDER, FG, INK, MINT, MINT_HOVER, PANEL, SUB, WARN, fill,
    },
    graphics,
    layout::{FOOT, Layout},
    linux::session::spec_for,
    player::Player,
    text::Text,
};
use anyhow::Result;
use featherdroid::Profile;
use sdl2::{pixels::Color, rect::Rect, render::WindowCanvas};

const SELECTED: Color = Color::RGB(22, 56, 67);
const MARGIN: i32 = 28;

pub(crate) fn paint_library(
    c: &mut WindowCanvas,
    t: &mut Text,
    p: &Player,
    l: &Layout,
) -> Result<()> {
    t.clear_screen();
    toolbar(c, t, p, l)?;
    let width = l.library_row(0).width();
    let y = l.library_row(0).y();
    if let Some(err) = p.error.as_ref().or(p.apps_error.as_ref()) {
        t.label(
            c,
            if p.error.is_some() {
                "Android stopped"
            } else {
                "Cannot load apps"
            },
            (MARGIN, y),
            20,
            width,
            WARN,
        )?;
        for (i, line) in t.lines(err, 15, width).iter().take(5).enumerate() {
            t.label(c, line, (MARGIN, y + 38 + i as i32 * 22), 15, width, FG)?;
        }
    } else if p.apps.is_empty() {
        empty_state(c, t, p, l)?;
    } else {
        let start = p.scroll_offset;
        let end = (start + l.library_max_rows()).min(p.apps.len());
        for idx in start..end {
            paint_row(c, t, p, l, idx)?;
        }
        let note = if p.apps.len() > l.library_max_rows() {
            format!("{}–{end} of {} apps", start + 1, p.apps.len())
        } else if p.profile == Profile::Lite {
            "Lite runs one game at a time. Use General for other apps.".into()
        } else {
            String::new()
        };
        let note_y = l.library_row(end.saturating_sub(start)).y() + 5;
        if !note.is_empty() && note_y + 24 < l.h as i32 - FOOT as i32 - 72 {
            for (i, line) in t.lines(&note, 14, width).iter().enumerate() {
                t.label(c, line, (MARGIN, note_y + i as i32 * 21), 14, width, SUB)?;
            }
        }
    }
    session_info(c, t, p, l)
}

fn toolbar(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    let r = l.library_install_rect(p.running());
    let title = if p.profile == Profile::Lite {
        "Game library"
    } else {
        "App library"
    };
    let title_w = (r.x() - MARGIN - 10).max(1) as u32;
    t.label(
        c,
        title,
        (MARGIN, r.y() + 1),
        if title_w < 245 { 25 } else { 32 },
        title_w,
        FG,
    )?;
    let ready = p.can_install();
    let bg = if !ready {
        PANEL
    } else if p.hover_install {
        MINT_HOVER
    } else {
        BTN_BG
    };
    let fg = if !ready {
        DISABLED_FG
    } else if p.hover_install {
        INK
    } else {
        MINT
    };
    fill(c, r, bg)?;
    t.label(c, "Install APK", (r.x() + 13, r.y() + 12), 15, 90, fg)?;
    t.label(c, "Alt+I", (r.right() - 46, r.y() + 14), 13, 44, fg)?;
    if p.running() {
        let rr = l.library_refresh_rect();
        fill(c, rr, if p.hover_refresh { BTN_HOVER } else { PANEL })?;
        let text = if p.loading_apps {
            "Loading…"
        } else {
            "Refresh  F6"
        };
        let color = if p.android_boot_complete() && !p.app_busy() {
            FG
        } else {
            DISABLED_FG
        };
        t.label(
            c,
            text,
            (rr.x() + 12, rr.y() + 12),
            15,
            rr.width().saturating_sub(14).max(1),
            color,
        )?;
    }
    let hint = if let Some(path) = &p.startup_apk {
        format!(
            "Queued for startup: {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    } else {
        "Drop an APK or split-APK folder here, or pick an APK.".into()
    };
    t.label(
        c,
        &hint,
        (MARGIN, r.y() + 52),
        15,
        l.library_row(0).width(),
        SUB,
    )
}

fn empty_state(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    let (heading, body) = if !p.running() {
        (
            "Start Android to see your apps",
            "Press Space or click Start. Your installed apps will appear here.",
        )
    } else if p.loading_apps || !p.android_boot_complete() {
        (
            "Loading your apps…",
            "Android will update this list when it’s ready.",
        )
    } else {
        (
            "No apps found",
            "Install an APK or press F6 to check again.",
        )
    };
    let y = (l.h as i32 - 88) / 2;
    let width = l.library_row(0).width().saturating_sub(110).max(1);
    t.logo(c, Rect::new(MARGIN, y, 88, 88))?;
    let x = MARGIN + 110;
    t.label(
        c,
        heading,
        (x, y + 4),
        if width < 400 { 20 } else { 23 },
        width,
        FG,
    )?;
    for (i, line) in t.lines(body, 15, width).iter().enumerate() {
        t.label(c, line, (x, y + 42 + i as i32 * 21), 15, width, SUB)?;
    }
    Ok(())
}

fn session_info(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout) -> Result<()> {
    let y = l.h as i32 - FOOT as i32 - 72;
    let width = l.library_row(0).width();
    let spec = spec_for(p.profile, p.preset);
    fill(c, Rect::new(MARGIN, y, width, 1), DIVIDER)?;
    let storage = if p.data_dir.is_some() {
        "Data saved on disk"
    } else {
        "Data erased on stop"
    };
    let info = format!(
        "{} MiB RAM  /  {} × {}  /  {} fps cap  /  {storage}",
        spec.mib, spec.width, spec.height, spec.fps
    );
    t.label(c, &info, (MARGIN, y + 12), 14, width, FG)?;
    t.label(c, graphics::gpu_summary(), (MARGIN, y + 37), 13, width, SUB)
}

fn paint_row(c: &mut WindowCanvas, t: &mut Text, p: &Player, l: &Layout, idx: usize) -> Result<()> {
    let slot = idx - p.scroll_offset;
    let entry = &p.apps[idx];
    let r = l.library_row(slot);
    let selected = p.focus.is_none() && p.selected_app == idx;
    let hovered = p.hover_row == Some(idx);
    fill(
        c,
        r,
        if hovered {
            BTN_HOVER
        } else if selected {
            SELECTED
        } else {
            PANEL
        },
    )?;
    if selected {
        fill(c, Rect::new(r.x(), r.y(), 4, r.height()), MINT)?;
    }
    let (symbol, accent) = match entry.package.as_str() {
        "com.mobilechess.gp" => ('♟', Color::RGB(252, 205, 121)),
        "com.netmarble.skiagb" => ('♜', Color::RGB(174, 176, 255)),
        _ => (
            entry
                .label
                .chars()
                .next()
                .unwrap_or('?')
                .to_ascii_uppercase(),
            MINT,
        ),
    };
    let tile = Rect::new(r.x() + 15, r.y() + 12, 46, 46);
    fill(c, tile, INK)?;
    t.label(
        c,
        &symbol.to_string(),
        (tile.x() + 10, tile.y() + 6),
        29,
        36,
        accent,
    )?;
    let active = p.active_app.as_deref() == Some(&entry.package) && p.android_ready();
    let show_running = active && r.width() >= 560;
    let name_w = r
        .width()
        .saturating_sub(if show_running { 258 } else { 204 })
        .max(1);
    t.label(
        c,
        &entry.label,
        (r.x() + 76, r.y() + 11),
        if name_w < 310 { 16 } else { 17 },
        name_w,
        FG,
    )?;
    t.label(c, &entry.package, (r.x() + 76, r.y() + 38), 14, name_w, SUB)?;
    if active {
        if show_running {
            t.label(c, "Running", (r.right() - 170, r.y() + 25), 14, 74, MINT)?;
        }
        let sr = l.library_stop_rect(slot);
        fill(c, sr, BTN_BG)?;
        t.label(c, "Stop", (sr.x() + 20, sr.y() + 12), 15, 46, FG)?;
    } else {
        let (status, color) = if !p.running() {
            ("Start Android", SUB)
        } else if !p.android_boot_complete() {
            ("Starting…", SUB)
        } else if p.app_busy() {
            ("Updating…", SUB)
        } else if entry.installed {
            ("Launch", MINT)
        } else {
            ("Not installed", SUB)
        };
        t.label(c, status, (r.right() - 122, r.y() + 25), 15, 118, color)?;
    }
    Ok(())
}
