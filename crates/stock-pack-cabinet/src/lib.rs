//! Cabinet industry pack (same-process plugin).
//! Boundary: validates cabinet attributes, expands a design breakdown into
//! component SKU lines, computes dealer prices. It only produces order
//! drafts for the core; it never writes movements or bypasses confirmation.
use serde_json::{json, Value};
use stock_app::core::{Auth, Core, CoreError, Store, R};

pub const DOOR_STYLES: [&str; 5] = ["shaker", "flat-panel", "raised-panel", "slab", "glass"];
pub const FINISHES: [&str; 6] = ["white", "grey", "navy", "natural-oak", "walnut", "black"];

pub fn validate_cabinet_attrs(attrs: &Value) -> R<Value> {
    let door = attrs["doorStyle"].as_str().unwrap_or_default();
    let finish = attrs["finish"].as_str().unwrap_or_default();
    if !DOOR_STYLES.contains(&door) {
        return Err(CoreError(
            400,
            format!(
                "invalid doorStyle: {door} (allowed: {})",
                DOOR_STYLES.join(", ")
            ),
        ));
    }
    if !FINISHES.contains(&finish) {
        return Err(CoreError(
            400,
            format!(
                "invalid finish: {finish} (allowed: {})",
                FINISHES.join(", ")
            ),
        ));
    }
    for k in ["widthMm", "heightMm", "depthMm"] {
        let v = attrs[k].as_f64().unwrap_or(0.0);
        if !(100.0..=3000.0).contains(&v) {
            return Err(CoreError(
                400,
                format!("invalid {k}: {v} (expected 100..3000 mm)"),
            ));
        }
    }
    Ok(
        json!({"kind": "cabinet", "doorStyle": door, "finish": finish,
              "widthMm": attrs["widthMm"], "heightMm": attrs["heightMm"],
              "depthMm": attrs["depthMm"], "designRef": attrs["designRef"]}),
    )
}

pub fn cabinet_order_draft<S: Store>(core: &Core<S>, auth: &Auth, input: &Value) -> R<Value> {
    let cabinets = input["cabinets"].as_array().cloned().unwrap_or_default();
    if cabinets.is_empty() {
        return Err(CoreError(
            400,
            "cabinet order needs at least one cabinet".into(),
        ));
    }
    let mut lines: Vec<Value> = Vec::new();
    for cab in &cabinets {
        let attrs = validate_cabinet_attrs(&cab["attrs"])?;
        let breakdown = cab["breakdown"].as_array().cloned().unwrap_or_default();
        if breakdown.is_empty() {
            return Err(CoreError(
                400,
                "cabinet line needs a breakdown into component SKUs".into(),
            ));
        }
        for item in &breakdown {
            core.sku_by_code(auth, item["skuCode"].as_str().unwrap_or_default())?;
        }
        let cab_qty = cab["qty"].as_f64().unwrap_or(1.0);
        let bom_ref = attrs["designRef"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| input["externalRef"].as_str().map(|s| s.to_string()));
        lines.push(
            json!({"qty": cab_qty, "unit": "pcs", "unitPrice": cab["unitPrice"],
                          "attrs": attrs, "bomRef": bom_ref}),
        );
        for item in &breakdown {
            lines.push(json!({"skuCode": item["skuCode"],
                              "qty": item["qty"].as_f64().unwrap_or(0.0) * cab_qty,
                              "unit": item["unit"], "bomRef": bom_ref}));
        }
    }
    core.create_order(
        auth,
        &json!({
            "type": "sales", "partnerId": input["partnerId"], "warehouseId": input["warehouseId"],
            "priceListId": input["priceListId"], "externalRef": input["externalRef"],
            "idempotencyKey": input["idempotencyKey"], "lines": lines,
            "note": "cabinet pack order (design breakdown)",
        }),
    )
}

pub fn dealer_price<S: Store>(
    core: &Core<S>,
    auth: &Auth,
    list_id: &str,
    sku_code: &str,
    dealer_id: &str,
) -> R<f64> {
    let sku = core.sku_by_code(auth, sku_code)?;
    core.resolve_price(
        auth,
        list_id,
        sku["id"].as_str().unwrap_or_default(),
        Some(dealer_id),
    )?
    .map(|m| m.dollars())
    .ok_or_else(|| CoreError(404, format!("no price for {sku_code} in price list")))
}

// ---- CabinetX sync surface (sync stage: CabinetX stays order source) ----
pub fn sync_catalog<S: Store>(core: &Core<S>, auth: &Auth, items: &[Value]) -> R<Value> {
    let (mut created, mut existing) = (0, 0);
    let mut products = core.export_all(auth)?["products"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for item in items {
        let code = item["skuCode"].as_str().unwrap_or_default();
        if core.sku_by_code(auth, code).is_ok() {
            existing += 1;
            continue;
        }
        let pname = item["productName"].as_str().unwrap_or_default();
        let product = match products.iter().find(|p| p["name"].as_str() == Some(pname)) {
            Some(p) => p.clone(),
            None => {
                let p = core.create_product(auth, pname, item["category"].as_str())?;
                products.push(p.clone());
                p
            }
        };
        core.create_sku(
            auth,
            product["id"].as_str().unwrap_or_default(),
            code,
            &json!({
                "variant": item["variant"], "unit": item["unit"], "kind": item["kind"],
                "reorderPoint": item["reorderPoint"].as_f64().unwrap_or(0.0),
            }),
        )?;
        created += 1;
    }
    Ok(json!({"created": created, "existing": existing}))
}

pub fn sync_dealers<S: Store>(core: &Core<S>, auth: &Auth, dealers: &[Value]) -> R<Value> {
    let (mut created, mut existing) = (0, 0);
    let partners = core.list_partners(auth, None)?;
    for d in dealers {
        let ext = d["externalRef"].as_str().unwrap_or_default();
        if partners
            .iter()
            .any(|p| p["external_ref"].as_str() == Some(ext))
        {
            existing += 1;
            continue;
        }
        core.create_partner(
            auth,
            d["name"].as_str().unwrap_or_default(),
            &["dealer".into(), "customer".into()],
            &json!({"externalRef": ext, "email": d["email"]}),
        )?;
        created += 1;
    }
    Ok(json!({"created": created, "existing": existing}))
}

pub fn committable_for<S: Store>(
    core: &Core<S>,
    auth: &Auth,
    sku_codes: Option<&[String]>,
) -> R<Vec<Value>> {
    let rows = core.stock(auth, None, None)?;
    Ok(rows
        .into_iter()
        .filter(|r| {
            sku_codes
                .map(|c| {
                    c.iter()
                        .any(|x| x == r["code"].as_str().unwrap_or_default())
                })
                .unwrap_or(true)
        })
        .map(|r| {
            json!({
                "skuCode": r["code"], "warehouse": r["warehouse_name"],
                "onHand": r["on_hand"], "reserved": r["reserved"], "inTransit": r["in_transit"],
                "available": r["available"], "committable": r["committable"],
                "updatedAt": r["updated_at"], "source": "openbizstock-ledger",
            })
        })
        .collect())
}
