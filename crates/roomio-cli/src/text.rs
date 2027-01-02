//! Plain text output.

use roomio_core::geom::tidy;
use roomio_core::{Id, Lighting, Material, Model, OpeningKind, Report, UnitSystem};
use roomio_store::Entry;
use roomio_store::{Settings, Theme};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn report(r: &Report) -> String {
    let u = r.units;
    let area = |m2: f64| u.area(m2 * 1e6);
    let point = |p: roomio_core::Pt| format!("{}, {}", u.length(p.x), u.length(p.y));
    let mut s = format!("{}, {}\n", r.name, area(r.total_area_m2));
    for f in &r.floors {
        let _ = writeln!(
            s,
            "\nFloor {}: {}, {}, ceiling {}",
            f.id,
            f.name,
            area(f.area_m2),
            u.length(f.height)
        );
        for room in &f.rooms {
            let walls: Vec<String> =
                room.walls.iter().map(|w| format!("{} {}", w.side, w.id)).collect();
            let _ = writeln!(
                s,
                "  room {}: {}, {} ({} × {}), walls: {}",
                room.id,
                room.name,
                area(room.area_m2),
                u.length(room.size[0]),
                u.length(room.size[1]),
                walls.join(", ")
            );
            for p in &room.patches {
                let (id, material) = (p.patch.id, &p.patch.material);
                let _ = writeln!(s, "    floor patch {id}: {material}, {}", area(p.area_m2));
            }
        }
        for w in &f.walls {
            let _ = writeln!(
                s,
                "  wall {}: {} from ({}) to ({}), {} thick",
                w.id,
                u.length(w.length),
                point(w.a),
                point(w.b),
                u.length(w.thickness)
            );
        }
        for o in &f.openings {
            let kind = match o.kind {
                OpeningKind::Door => "door",
                OpeningKind::Window => "window",
                OpeningKind::Opening => "opening",
            };
            let _ = writeln!(
                s,
                "  {kind} {}: {} × {} in wall {}, {} from its start{}",
                o.id,
                u.length(o.width),
                u.length(o.height),
                o.wall,
                u.length(o.offset),
                if o.closed { ", closed" } else { "" }
            );
        }
        for i in &f.items {
            let room = i.room.map_or("outside".into(), |r| format!("in room {r}"));
            let _ = writeln!(
                s,
                "  item {}: {} at ({}), turned {}°{}, {room}",
                i.item.id,
                i.item.name,
                point(i.item.at),
                i.item.rotation,
                if i.item.flipped { ", flipped" } else { "" }
            );
        }
    }
    s
}

/// The lines of a report that are about these objects.
pub fn objects(r: &Report, kinds: &BTreeMap<Id, &str>, ids: &[Id]) -> String {
    let report = report(r);
    let line = |id: &Id| {
        let start = format!("{} {id}:", kinds.get(id)?);
        report.lines().map(str::trim).find(|l| l.starts_with(&start)).map(|l| format!("{l}\n"))
    };
    ids.iter().filter_map(line).collect()
}

pub fn settings(s: &Settings) -> String {
    let theme = match s.theme {
        Theme::Light => "light",
        Theme::Dark => "dark",
    };
    let on = |v| if v { "on" } else { "off" };
    format!(
        "Theme: {theme}\nSnap to grid: {}\n3D outlines: {}\nRealistic light: {}\nLight resolution: {}%\nEye height: {}\nField of view: {}°",
        on(s.grid),
        on(s.outlines),
        on(s.realistic),
        s.light_resolution,
        UnitSystem::Metric.length(s.eye_height),
        s.fov,
    )
}

pub fn models(list: &[&Model], u: UnitSystem) -> String {
    list.iter()
        .map(|m| {
            let [w, d, h] = m.size.map(|v| u.length(v));
            format!("{:<16} {} ({}), {w} × {d} × {h}\n", m.key, m.name, m.category)
        })
        .collect()
}

pub fn materials(list: &[&Material]) -> String {
    list.iter()
        .map(|m| {
            let texture = if m.texture.is_some() { ", textured" } else { "" };
            format!("{:<16} {} {}{texture}\n", m.key, m.color, m.name)
        })
        .collect()
}

pub fn history(entries: &[Entry]) -> String {
    if entries.is_empty() {
        return "No versions yet. Save one with: roomio version save FILE NAME".into();
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    entries
        .iter()
        .map(|e| {
            let age = match now - e.time {
                s if s < 60 => "just now".into(),
                s if s < 3600 => format!("{} min ago", s / 60),
                s if s < 86400 => format!("{} h ago", s / 3600),
                s => format!("{} days ago", s / 86400),
            };
            let mark = if e.is_current { "*" } else { " " };
            let name = e.name.as_ref().map(|n| format!("  [{n}]")).unwrap_or_default();
            format!("{mark} {:>5}  {:<12} {}{name}\n", e.id, age, e.label)
        })
        .collect()
}

pub fn lighting(l: &Lighting) -> String {
    let percent = |v: f64| format!("{}%", tidy(v * 100.0));
    let look = l.look().map_or("own".into(), |l| format!("{l:?}").to_lowercase());
    let rows = [
        ("look", look),
        ("lamps", format!("{:?}", l.lamps).to_lowercase()),
        ("lamplight", percent(l.lamplight)),
        ("sunlight", percent(l.sunlight)),
        ("skylight", percent(l.skylight)),
        ("view", percent(l.view)),
        ("exposure", format!("{} stops", tidy(l.exposure))),
        ("contrast", percent(l.contrast)),
        ("highlights", percent(l.highlights)),
        ("warmth", percent(l.warmth)),
        ("saturation", percent(l.saturation)),
    ];
    rows.map(|(name, value)| format!("{name:<10}  {value}")).join("\n")
}
