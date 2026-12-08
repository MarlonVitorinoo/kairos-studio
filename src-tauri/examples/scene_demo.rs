use kairos_studio_lib::scene::{self, Canvas, Layer, Scene};
use std::path::PathBuf;

/// Utilitário de demonstração: monta uma cena (cor + imagem + texto) e imprime,
/// em JSON, as entradas e o filter_complex exatamente como `plan()` gera.
fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tmp");
    let scene = Scene {
        layers: vec![
            Layer {
                id: "fundo".to_string(),
                kind: scene::COLOR.to_string(),
                color: "#0B0D10".to_string(),
                ..Layer::default()
            },
            Layer {
                id: "logo".to_string(),
                kind: scene::IMAGE.to_string(),
                path: root.join("logo.png").to_string_lossy().to_string(),
                x: 560,
                y: 40,
                width: 120,
                height: 120,
                ..Layer::default()
            },
            Layer {
                id: "titulo".to_string(),
                kind: scene::TEXT.to_string(),
                text: "JapaLive AO VIVO".to_string(),
                color: "#FFFFFF".to_string(),
                font_size: 72,
                x: 40,
                y: 980,
                ..Layer::default()
            },
        ],
        ..Scene::default()
    };

    let plan = scene::plan(
        &scene,
        Canvas {
            width: 720,
            height: 1280,
        },
        30,
        "fit",
        &root.join("scene-text"),
    )
    .unwrap();

    let inputs: Vec<String> = plan.inputs.iter().flatten().cloned().collect();
    let json = serde_json::json!({ "inputs": inputs, "filter": plan.filter });
    println!("{}", serde_json::to_string(&json).unwrap());
}
