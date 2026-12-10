//! Découpages de cartes : les zones d'un espace — caisses, secteurs, agences — faites de
//! départements regroupés ou importées en GeoJSON. Toutes les cartes de l'espace peuvent les
//! colorer ; seuls ses administrateurs les écrivent. Un découpage n'ouvre aucun droit : ce ne
//! sont que des contours et des noms, sans donnée.

use crate::access::content_index;
use crate::common::{exec, many, one, text, val};
use eodia_base::audit::{audit, Audited};
use eodia_base::db::Row;
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::{params, Actor, AppError, AppState};
use serde_json::{json, Map, Value};

const COLUMNS: &str = "id, name, source, zones, updated_at";

fn dto(r: &Row, with_shape: bool) -> Value {
    let mut m = Map::new();
    for k in ["id", "name", "source", "zones", "updated_at"] {
        m.insert(k.into(), val(r, k));
    }
    if with_shape {
        m.insert("shape".into(), val(r, "shape"));
    }
    Value::Object(m)
}

async fn assert_admin(st: &AppState, actor: &Actor) -> Result<(), AppError> {
    if !content_index(st, &actor.user_id, &actor.workspace_id).await?.admin {
        return Err(forbidden(Some("Seul un administrateur de l’espace crée ou modifie un découpage.")));
    }
    Ok(())
}

pub async fn list_layers(st: &AppState, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let rows = many(st, &format!("SELECT {COLUMNS} FROM map_layer WHERE workspace_id = $1 ORDER BY lower(name)"), &params![actor.workspace_id]).await?;
    Ok(rows.iter().map(|r| dto(r, false)).collect())
}

/// A layer with its contours, by its id alone — as a shared dashboard's map asks for it.
pub async fn layer_shape(st: &AppState, id: &str) -> Result<Value, AppError> {
    let row = one(st, &format!("SELECT {COLUMNS}, shape FROM map_layer WHERE id = $1"), &params![id])
        .await?
        .ok_or_else(|| not_found(Some("Découpage introuvable.")))?;
    Ok(dto(&row, true))
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// The zones given, cleaned, and the contours kept: one feature per zone, its geometry a
/// polygon, its properties those of the zone — what the browser matches the data against.
fn clean(input: &Value) -> Result<(Vec<Value>, Value), AppError> {
    let mut zones = vec![];
    let mut seen = std::collections::HashSet::new();
    for z in input.get("zones").and_then(Value::as_array).into_iter().flatten() {
        let id = z["id"].as_str().unwrap_or("").trim().to_string();
        let name = z["name"].as_str().unwrap_or("").trim().to_string();
        if id.is_empty() || name.is_empty() || !seen.insert(id.clone()) {
            return Err(invalid("Chaque zone a un nom, et deux zones ne partagent pas le même identifiant.", None));
        }
        let code = z["code"].as_str().map(str::trim).unwrap_or("").to_string();
        zones.push(json!({
            "id": id,
            "name": name,
            "code": code,
            "aliases": strings(z.get("aliases")),
            "departements": strings(z.get("departements")),
        }));
    }
    let mut features = vec![];
    for f in input.pointer("/shape/features").and_then(Value::as_array).into_iter().flatten() {
        let geometry = &f["geometry"];
        if !matches!(geometry["type"].as_str(), Some("Polygon" | "MultiPolygon")) || !geometry["coordinates"].is_array() {
            continue;
        }
        let id = f.pointer("/properties/id").and_then(Value::as_str).unwrap_or("");
        let Some(zone) = zones.iter().find(|z| z["id"] == id) else { continue };
        let mut k = vec![zone["name"].clone()];
        if zone["code"].as_str().is_some_and(|c| !c.is_empty()) {
            k.push(zone["code"].clone());
        }
        k.extend(zone["aliases"].as_array().cloned().unwrap_or_default());
        features.push(json!({
            "type": "Feature",
            "properties": { "id": id, "fr": zone["name"], "k": k },
            "geometry": { "type": geometry["type"], "coordinates": geometry["coordinates"] },
        }));
    }
    Ok((zones, json!({ "type": "FeatureCollection", "features": features })))
}

const NAME_KEYS: [&str; 6] = ["name", "nom", "libelle", "label", "NAME", "NOM"];

fn prop_text(props: &Value, key: &str) -> String {
    match &props[key] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A list given as an array or as « a, b ; c ».
fn prop_list(v: &Value) -> Vec<Value> {
    match v {
        Value::String(s) => s.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).map(|s| json!(s)).collect(),
        Value::Array(_) => strings(Some(v)).into_iter().map(Value::from).collect(),
        _ => vec![],
    }
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(56).collect();
    if out.is_empty() { "zone".into() } else { out }
}

/// A plain GeoJSON, its zones read off its features — when the input gives none: each feature
/// named by `name_property` (else `name`, `nom`…), coded by `code_property` (else `code`), the
/// features of one name gathered into one zone.
fn zones_from_shape(input: &Value) -> Value {
    if input.get("zones").is_some_and(|z| !z.is_null()) {
        return input.clone();
    }
    let name_key = input["name_property"].as_str();
    let code_key = input["code_property"].as_str().unwrap_or("code");
    let mut order: Vec<String> = vec![];
    let mut by_name: std::collections::HashMap<String, (Value, Vec<Value>)> = Default::default();
    for f in input.pointer("/shape/features").and_then(Value::as_array).into_iter().flatten() {
        let g = &f["geometry"];
        let parts: Vec<Value> = match (g["type"].as_str(), g["coordinates"].as_array()) {
            (Some("Polygon"), Some(_)) => vec![g["coordinates"].clone()],
            (Some("MultiPolygon"), Some(polys)) => polys.clone(),
            _ => continue,
        };
        let props = &f["properties"];
        let name = match name_key {
            Some(k) => prop_text(props, k),
            None => NAME_KEYS.iter().map(|k| prop_text(props, k)).find(|n| !n.is_empty()).unwrap_or_default(),
        };
        if name.is_empty() {
            continue;
        }
        let entry = by_name.entry(name.clone()).or_insert_with(|| {
            order.push(name.clone());
            let zone = json!({
                "name": name,
                "code": prop_text(props, code_key),
                "aliases": prop_list(&props["aliases"]),
                "departements": prop_list(&props["departements"]),
            });
            (zone, vec![])
        });
        entry.1.extend(parts);
    }
    let mut taken = std::collections::HashSet::new();
    let mut zones = vec![];
    let mut features = vec![];
    for name in order {
        let Some((mut zone, polys)) = by_name.remove(&name) else { continue };
        let base = slug(zone["code"].as_str().filter(|c| !c.is_empty()).unwrap_or(&name));
        let mut id = base.clone();
        let mut i = 2;
        while !taken.insert(id.clone()) {
            id = format!("{base}-{i}");
            i += 1;
        }
        zone["id"] = json!(id);
        features.push(json!({ "type": "Feature", "properties": { "id": id }, "geometry": { "type": "MultiPolygon", "coordinates": polys } }));
        zones.push(zone);
    }
    let mut out = input.clone();
    out["zones"] = Value::Array(zones);
    out["shape"] = json!({ "type": "FeatureCollection", "features": features });
    out
}

/// A layer as a plain GeoJSON: one feature per zone, its name, code, other names and
/// départements in its properties — what `save_layer` reads back as it is.
pub async fn layer_geojson(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let row = one(st, &format!("SELECT {COLUMNS}, shape FROM map_layer WHERE id = $1 AND workspace_id = $2"), &params![id, actor.workspace_id])
        .await?
        .ok_or_else(|| not_found(Some("Découpage introuvable.")))?;
    Ok(geojson_of(&val(&row, "zones"), &val(&row, "shape")))
}

fn geojson_of(zones: &Value, shape: &Value) -> Value {
    let features: Vec<Value> = zones
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|z| {
            let f = shape["features"].as_array()?.iter().find(|f| f.pointer("/properties/id") == Some(&z["id"]))?;
            let mut props = Map::new();
            props.insert("name".into(), z["name"].clone());
            for k in ["code", "aliases", "departements"] {
                let v = &z[k];
                let empty = v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(Vec::is_empty);
                if !empty {
                    props.insert(k.into(), v.clone());
                }
            }
            Some(json!({ "type": "Feature", "properties": props, "geometry": f["geometry"] }))
        })
        .collect();
    json!({ "type": "FeatureCollection", "features": features })
}

async fn name_taken(st: &AppState, workspace: &str, name: &str, id: Option<&str>) -> Result<bool, AppError> {
    Ok(one(
        st,
        "SELECT 1 AS x FROM map_layer WHERE workspace_id = $1 AND lower(name) = lower($2) AND ($3::uuid IS NULL OR id <> $3::uuid)",
        &params![workspace, name, id],
    )
    .await?
    .is_some())
}

/// Creates a layer (`id` absent) or replaces one.
pub async fn save_layer(st: &AppState, actor: &Actor, id: Option<&str>, input: &Value) -> Result<Value, AppError> {
    assert_admin(st, actor).await?;
    let name = input["name"].as_str().unwrap_or("").trim();
    if name_taken(st, &actor.workspace_id, name, id).await? {
        return Err(invalid("Un découpage porte déjà ce nom.", None));
    }
    let plain = input.get("zones").is_none_or(Value::is_null);
    let input = &zones_from_shape(input);
    let source = input["source"].as_str().unwrap_or(if plain { "geojson" } else { "departements" });
    let (zones, shape) = clean(input)?;
    if zones.is_empty() {
        return Err(invalid("Aucune zone : chaque contour doit porter un nom (propriété « name » ou celle indiquée).", None));
    }
    let zones = Value::Array(zones).to_string();
    let shape = shape.to_string();
    let row = match id {
        Some(id) => one(
            st,
            &format!("UPDATE map_layer SET name = $3, source = $4, zones = $5, shape = $6, updated_at = now() WHERE id = $1 AND workspace_id = $2 RETURNING {COLUMNS}"),
            &params![id, actor.workspace_id, name, source, zones, shape],
        )
        .await?
        .ok_or_else(|| not_found(Some("Découpage introuvable.")))?,
        None => one(
            st,
            &format!("INSERT INTO map_layer (workspace_id, name, source, zones, shape, created_by) VALUES ($1, $2, $3, $4, $5, $6) RETURNING {COLUMNS}"),
            &params![actor.workspace_id, name, source, zones, shape, actor.user_id],
        )
        .await?
        .ok_or_else(|| invalid("Découpage non créé.", None))?,
    };
    let saved = text(&row, "id").unwrap_or_default().to_string();
    let action = if id.is_some() { "map_layer.update" } else { "map_layer.create" };
    audit(st, Some(&Audited::from(actor)), action, Some(("map_layer", Some(&saved))), json!({ "name": name })).await;
    Ok(dto(&row, false))
}

pub async fn delete_layer(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    assert_admin(st, actor).await?;
    let n = exec(st, "DELETE FROM map_layer WHERE id = $1 AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    if n == 0 {
        return Err(not_found(Some("Découpage introuvable.")));
    }
    audit(st, Some(&Audited::from(actor)), "map_layer.delete", Some(("map_layer", Some(id))), json!({})).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_one_polygon_per_known_zone() {
        let input = json!({
            "zones": [{ "id": "lb", "name": " Loire Bretagne ", "code": "LB", "departements": ["35", " ", "29"] }],
            "shape": { "features": [
                { "properties": { "id": "lb", "fr": "autre" }, "geometry": { "type": "Polygon", "coordinates": [[[0, 0], [1, 0], [0, 1], [0, 0]]] } },
                { "properties": { "id": "inconnue" }, "geometry": { "type": "Polygon", "coordinates": [] } },
                { "properties": { "id": "lb" }, "geometry": { "type": "Point", "coordinates": [0, 0] } }
            ] }
        });
        let (zones, shape) = clean(&input).unwrap();
        assert_eq!(zones[0]["name"], "Loire Bretagne");
        assert_eq!(zones[0]["departements"], json!(["35", "29"]));
        let features = shape["features"].as_array().unwrap();
        assert_eq!(features.len(), 1);
        assert_eq!(features[0]["properties"], json!({ "id": "lb", "fr": "Loire Bretagne", "k": ["Loire Bretagne", "LB"] }));
    }

    #[test]
    fn reads_the_zones_off_a_plain_geojson_and_gives_it_back() {
        let square = json!([[[0, 0], [1, 0], [0, 1], [0, 0]]]);
        let input = json!({ "name": "Caisses", "shape": { "type": "FeatureCollection", "features": [
            { "properties": { "nom": "Loire Bretagne", "code": "LB", "departements": "35, 29" }, "geometry": { "type": "Polygon", "coordinates": square } },
            { "properties": { "nom": "Loire Bretagne" }, "geometry": { "type": "MultiPolygon", "coordinates": [square] } },
            { "properties": { "nom": "Île-de-France" }, "geometry": { "type": "Polygon", "coordinates": square } },
            { "properties": {}, "geometry": { "type": "Polygon", "coordinates": square } }
        ] } });
        let (zones, shape) = clean(&zones_from_shape(&input)).unwrap();
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[0]["id"], "lb");
        assert_eq!(zones[0]["departements"], json!(["35", "29"]));
        assert_eq!(zones[1]["id"], "île-de-france");
        assert_eq!(shape["features"][0]["geometry"]["coordinates"].as_array().unwrap().len(), 2);
        let out = geojson_of(&Value::Array(zones.clone()), &shape);
        assert_eq!(out["features"][0]["properties"], json!({ "name": "Loire Bretagne", "code": "LB", "departements": ["35", "29"] }));
        assert_eq!(out["features"][1]["properties"], json!({ "name": "Île-de-France" }));
        // Read back as it is given.
        let (again, _) = clean(&zones_from_shape(&json!({ "shape": out }))).unwrap();
        assert_eq!(again, zones);
    }

    #[test]
    fn refuses_two_zones_of_one_id() {
        let input = json!({ "zones": [{ "id": "a", "name": "A" }, { "id": "a", "name": "B" }] });
        assert!(clean(&input).is_err());
    }
}
