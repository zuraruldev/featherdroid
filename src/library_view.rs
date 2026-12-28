use crate::{
    graphics,
    layout::{FOOT, Layout, TOP},
    linux::session::spec_for,
    player::Player,
    text::Text,
};
use anyhow::{Result, anyhow};
use featherdroid::Profile;
use sdl2::{pixels::Color, rect::Rect, render::WindowCanvas};

const PANEL: Color = Color::RGB(29, 33, 43);
const ROW_BG: Color = Color::RGB(37, 42, 54);
const ROW_HOVER: Color = Color::RGB(51, 58, 74);
const BTN_BG: Color = Color::RGB(45, 51, 65);
const BTN_HOVER: Color = Color::RGB(69, 78, 96);
const FG: Color = Color::RGB(242, 245, 250);
const SUB: Color = Color::RGB(183, 194, 211);
const DISABLED_FG: Color = Color::RGB(157, 164, 181);
const WARN: Color = Color::RGB(255, 169, 144);
const MINT: Color = Color::RGB(106, 232, 197);

fn sdl(e: String) -> anyhow::Error {
    anyhow!(e)
}

fn fill(c: &mut WindowCanvas, r: Rect, color: Color) -> Result<()> {
    c.set_draw_color(color);
    c.fill_rect(r).map_err(sdl)
}

pub(crate) fn paint_library(
    c: &mut WindowCanvas,
    t: &mut Text,
    p: &Player,
    l: &Layout,
) -> Result<()> {
    t.clear_screen();
    let sw = l.stage_width();
    let x = 28;
    let y = TOP as i32 + 20;
    let body_w = sw.saturating_sub(56).max(120);
    let header_w = sw.saturating_sub(176).max(160);
    let heading = if p.profile == Profile::Lite {
        "Lite Game Launcher"
    } else {
        "General App Library"
    };
    t.label(c, heading, (x, y), 24, header_w, FG)?;

    let spec = spec_for(p.profile, p.preset);
    let persist = if p.data_dir.is_some() {
        "Persistent /data"
    } else {
        "Ephemeral session"
    };
    let sub = format!(
        "{} MiB guest  |  {}x{} @ {} fps  |  CPU {}  |  {persist}",
        spec.mib,
        spec.width,
        spec.height,
        spec.fps,
        p.cpu.label(),
    );
    t.label(c, &sub, (x, y + 36), 13, body_w, SUB)?;
    t.label(c, graphics::gpu_summary(), (x, y + 58), 12, body_w, SUB)?;

    if p.android_ready() {
        let rr = l.library_refresh_rect();
        let bg = if p.loading_apps {
            PANEL
        } else if p.hover_refresh {
            BTN_HOVER
        } else {
            BTN_BG
        };
        fill(c, rr, bg)?;
        t.label(
            c,
            if p.loading_apps {
                "Loading..."
            } else {
                "Refresh"
            },
            (rr.x() + 16, rr.y() + 13),
            13,
            80,
            if p.loading_apps { DISABLED_FG } else { FG },
        )?;
    }

    if let Some(err) = &p.error {
        t.label(c, "Android stopped", (x, y + 102), 18, header_w, WARN)?;
        for (i, line) in t.lines(err, 14, body_w).iter().take(4).enumerate() {
            t.label(c, line, (x, y + 132 + i as i32 * 20), 14, body_w, WARN)?;
        }
        return Ok(());
    }
    if let Some(err) = &p.apps_error {
        t.label(
            c,
            &format!("App list error: {err}"),
            (x, y + 96),
            14,
            body_w,
            WARN,
        )?;
        return Ok(());
    }
    if p.loading_apps && p.apps.is_empty() {
        t.label(
            c,
            "Loading installed Android packages...",
            (x, y + 102),
            15,
            body_w,
            MINT,
        )?;
        return Ok(());
    }
    if p.apps.is_empty() {
        let empty = if p.running() {
            "No launchable apps reported yet. Click Refresh or install an APK with --apk FILE."
        } else {
            "Press Start to boot Android 12 and load your installed apps, or pass --persist --apk FILE."
        };
        for (i, line) in t.lines(empty, 15, body_w).iter().take(3).enumerate() {
            t.label(c, line, (x, y + 104 + i as i32 * 22), 15, body_w, SUB)?;
        }
        return Ok(());
    }

    let max_rows = l.library_max_rows();
    let start = p.scroll_offset.min(p.apps.len().saturating_sub(1));
    let end = (start + max_rows).min(p.apps.len());
    for (slot, (idx, entry)) in p.apps[start..end]
        .iter()
        .enumerate()
        .map(|(s, e)| (s, (start + s, e)))
    {
        paint_row(c, t, p, l, slot, idx, entry)?;
    }

    let note_y = l.library_row(end - start).y() + 6;
    if note_y + 20 < (l.h - FOOT) as i32 {
        if p.apps.len() > max_rows {
            let range = format!(
                "Showing {}-{} of {} apps (scroll wheel or Up/Down)",
                start + 1,
                end,
                p.apps.len()
            );
            t.label(c, &range, (x, note_y), 12, body_w, SUB)?;
        } else if p.profile == Profile::Lite {
            t.label(
                c,
                "Lite runs one game at a time (1536 MiB guest) and stops KVM automatically on exit.",
                (x, note_y),
                12,
                body_w,
                SUB,
            )?;
        }
    }
    Ok(())
}

fn paint_row(
    c: &mut WindowCanvas,
    t: &mut Text,
    p: &Player,
    l: &Layout,
    slot: usize,
    idx: usize,
    entry: &crate::games::AppEntry,
) -> Result<()> {
    let r = l.library_row(slot);
    let hovered = p.hover_row == Some(idx);
    let selected = p.focus.is_none() && p.selected_app == idx;
    fill(c, r, if hovered { ROW_HOVER } else { ROW_BG })?;
    if selected {
        c.set_draw_color(FG);
        c.draw_rect(Rect::new(
            r.x() - 2,
            r.y() - 2,
            r.width() + 4,
            r.height() + 4,
        ))
        .map_err(sdl)?;
    }
    let is_active = p.active_app.as_deref() == Some(entry.package.as_str());
    let name_w = r.width().saturating_sub(210).max(120);
    t.label(c, &entry.label, (r.x() + 14, r.y() + 8), 15, name_w, FG)?;
    t.label(c, &entry.package, (r.x() + 14, r.y() + 31), 12, name_w, SUB)?;

    if is_active && p.android_ready() {
        t.label(c, "Running", (r.right() - 170, r.y() + 18), 13, 74, MINT)?;
        let sr = l.library_stop_rect(slot);
        fill(c, sr, BTN_BG)?;
        t.label(c, "Stop", (sr.x() + 20, sr.y() + 14), 13, 46, FG)?;
    } else {
        let (status, color) = if !p.running() {
            ("Start VM", SUB)
        } else if !p.android_boot_complete() {
            ("Booting...", SUB)
        } else if entry.installed {
            ("Launch", MINT)
        } else {
            ("Install via --apk", SUB)
        };
        t.label(c, status, (r.right() - 148, r.y() + 18), 13, 136, color)?;
    }
    Ok(())
}
