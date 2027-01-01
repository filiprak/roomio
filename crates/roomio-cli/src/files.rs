//! Commands that bring files into a project.

use crate::args::{Axis, MaterialAction, ModelAction, PlanImageAction};
use crate::{Output, Reader, apply, edit, say, text};
use anyhow::{Context, Result, bail};
use roomio_core::{Command, Material, Pt};
use roomio_io::{Up, import};
use roomio_store::Store;
use serde_json::json;

pub fn model(action: ModelAction) -> Result<Output> {
    match action {
        ModelAction::List { file } => {
            let store = Store::open(&file)?;
            let models: Vec<_> = store.project().all_models().collect();
            say(text::models(&models, store.project().units), serde_json::to_value(&models)?)
        }
        ModelAction::Add { file, model, key, name, category, up, scale, light } => {
            let mut store = Store::open(&file)?;
            let up = match up {
                Axis::Y => Up::Y,
                Axis::Z => Up::Z,
            };
            if scale.is_some_and(|s| !(s > 0.0 && s.is_finite())) {
                bail!("--scale must be a positive number");
            }
            let found = import::model(store.project(), &model, up, scale)?;
            let mut entry = found.entry;
            entry.key = key.unwrap_or(entry.key);
            entry.name = name.unwrap_or(entry.name);
            entry.category = category.unwrap_or(entry.category);
            entry.light = light.or(entry.light);
            entry.asset = store.add_asset(&found.data, found.extension)?;
            apply(&mut store, &[Command::AddModel { model: entry.clone() }])?;
            let [w, d, h] = entry.size.map(|v| store.project().units.length(v));
            say(
                format!("Imported '{}' ({}), {w} × {d} × {h}", entry.key, entry.name),
                json!({ "model": entry, "revision": store.revision() }),
            )
        }
        ModelAction::Rm { file, key } => edit(&file, |_| Ok(Command::RemoveModel { key })),
    }
}

pub fn add_material(action: MaterialAction) -> Result<Output> {
    let MaterialAction::Add { file, key, color, texture, tile, name, roughness, metallic } = action
    else {
        bail!("not an add action")
    };
    let mut store = Store::open(&file)?;
    let project = store.project();
    let tile = Reader(project).maybe(&tile)?;
    // Redefining keeps what is not mentioned.
    let old = project.materials.iter().find(|m| m.key == key).cloned();
    let imported =
        texture.map(|t| import::texture(project, &t, tile.unwrap_or(1000.0))).transpose()?;
    let asset = match &imported {
        Some(i) => Some(store.add_asset(&i.data, i.extension)?),
        None => old.as_ref().and_then(|m| m.texture.clone()),
    };
    let material = Material {
        name: name
            .or(old.as_ref().map(|m| m.name.clone()))
            .or(imported.map(|i| i.entry.name))
            .unwrap_or_else(|| key.clone()),
        color: color.unwrap_or_else(|| "#ffffff".into()),
        texture: asset,
        tile: tile.or(old.map(|m| m.tile)).unwrap_or(1000.0),
        key,
        roughness,
        metallic,
    };
    apply(&mut store, &[Command::SetMaterial { material }])
}

pub fn plan_image(action: PlanImageAction) -> Result<Output> {
    match action {
        PlanImageAction::Set { file, image, at, width, opacity, on } => {
            let mut store = Store::open(&file)?;
            let read = Reader(store.project());
            let (at, width, floor) = (read.point(&at)?, read.length(&width)?, read.floor(&on)?);
            let found = import::underlay(&image, at, width)?;
            let mut underlay = found.entry;
            underlay.opacity = opacity;
            underlay.asset = store.add_asset(&found.data, found.extension)?;
            apply(&mut store, &[Command::SetUnderlay { floor, underlay: Some(underlay.clone()) }])?;
            let [w, h] = underlay.pixels;
            say(
                format!("Placed the image ({w} × {h} pixels)"),
                json!({ "underlay": underlay, "revision": store.revision() }),
            )
        }
        PlanImageAction::Scale { file, from, to, length, pixels, on } => edit(&file, |r| {
            let floor = r.floor(&on)?;
            let point = |text: &str| -> Result<Pt> {
                if !pixels {
                    return r.point(text);
                }
                let id = floor.unwrap_or(r.0.floors[0].id);
                let u = r.0.floor(id).and_then(|f| f.underlay.as_ref());
                let u = u.context("this floor has no plan image to scale")?;
                let (x, y) = text
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
                    .with_context(|| format!("'{text}' should look like 120,340"))?;
                Ok(u.at + roomio_core::pt(x, y) * u.mm_per_px)
            };
            Ok(Command::CalibrateUnderlay {
                floor,
                from: point(&from)?,
                to: point(&to)?,
                length: r.length(&length)?,
            })
        }),
        PlanImageAction::Rm { file, on } => {
            edit(&file, |r| Ok(Command::SetUnderlay { floor: r.floor(&on)?, underlay: None }))
        }
    }
}
