pub mod lsb;
pub mod tpword;

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Serialize, Deserialize)]
pub struct Probe {
    pub name: String,
    pub ready: bool,
}

#[wasm_bindgen]
pub fn make_payload(name: &str) -> String {
    let data = Probe {
        name: name.to_string(),
        ready: true,
    };

    serde_json::to_string(&data).unwrap()
}

#[wasm_bindgen]
pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

pub mod cabinet;
pub mod func_table;
pub mod host_ui;
pub mod memory_db;
pub mod menu_items;
pub mod prop_table;
pub mod vm_eval;
pub mod vm_ir;
pub mod vm_project;
pub mod vm_runtime;
pub mod wasm_api;
pub mod width;

pub mod gauge;
