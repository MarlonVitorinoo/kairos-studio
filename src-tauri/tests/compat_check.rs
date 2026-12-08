use kairos_studio_lib::types::AppConfig;

#[test]
fn config_antiga_sem_cenas_migra_para_primeira_cena() {
    let json = r#"{"sourceKind":"window","monitorIndex":1,"windowHwnd":123456,"drawMouse":false,"width":720,"height":1280,"fps":30}"#;
    let mut cfg: AppConfig = serde_json::from_str(json).unwrap();
    cfg.normalize();

    assert_eq!(cfg.scenes.len(), 1);
    assert_eq!(cfg.scenes[0].layers.len(), 1);
    let layer = &cfg.scenes[0].layers[0];
    assert_eq!(layer.kind, "window");
    assert_eq!(layer.monitor_index, 1);
    assert_eq!(layer.window_hwnd, 123456);
    assert!(!layer.draw_mouse);
    assert_eq!((layer.width, layer.height, layer.x, layer.y), (0, 0, 0, 0));
    assert_eq!(cfg.active_scene_id, cfg.scenes[0].id);
}

#[test]
fn config_antiga_de_tela_vira_fonte_de_tela() {
    let json = r#"{"sourceKind":"monitor","monitorIndex":0,"drawMouse":true}"#;
    let mut cfg: AppConfig = serde_json::from_str(json).unwrap();
    cfg.normalize();
    assert_eq!(cfg.scenes[0].layers[0].kind, "screen");
    assert!(cfg.scenes[0].layers[0].draw_mouse);
}

#[test]
fn cena_sem_id_e_cena_ativa_invalida_sao_corrigidas() {
    let json = r#"{"activeSceneId":"nao-existe","scenes":[{"name":"A","layers":[]}]}"#;
    let mut cfg: AppConfig = serde_json::from_str(json).unwrap();
    cfg.normalize();
    assert_eq!(cfg.scenes[0].id, "cena-1");
    assert_eq!(cfg.active_scene_id, "cena-1");
}
