pub const RTMP_URL: &str = "rtmp://live.restream.io/live";
pub const RTMP_URL_SRT: &str = "srt://live.restream.io:2010"; // só como referência, não use ainda
pub const DASHBOARD_URL: &str = "https://app.restream.io/channels";

const STREAM_KEY_ENDPOINT: &str = "https://api.restream.io/v2/user/streamKey";
const CHANNELS_ENDPOINT: &str = "https://api.restream.io/v2/user/channels";
const PLATFORMS_ENDPOINT: &str = "https://api.restream.io/v2/platforms";

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct RestreamChannel {
    pub id: u64,
    pub platform_id: u64,
    /// Nome da plataforma vindo de /v2/platforms; se não houver, "Canal <id>".
    pub platform: String,
    pub display_name: String,
    pub channel_url: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(15))
        .build()
}

// Chamada autenticada; o token só vai no header, nunca em mensagem de erro.
fn get_authorized(
    agent: &ureq::Agent,
    url: &str,
    token: &str,
    scope: &str,
) -> Result<String, String> {
    match agent
        .get(url)
        .set("Authorization", &format!("Bearer {token}"))
        .call()
    {
        Ok(resp) => resp
            .into_string()
            .map_err(|e| format!("Não foi possível ler a resposta do Restream: {e}")),
        Err(ureq::Error::Status(401, _)) => Err("Token do Restream inválido ou expirado.".into()),
        Err(ureq::Error::Status(403, _)) => Err(format!("O token não tem a permissão {scope}.")),
        Err(ureq::Error::Status(code, _)) => Err(format!("O Restream respondeu HTTP {code}.")),
        Err(ureq::Error::Transport(e)) => Err(format!("Não foi possível falar com o Restream: {e}")),
    }
}

pub fn fetch_stream_key(token: &str) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Cole o token de acesso do Restream.".into());
    }

    let body = get_authorized(&agent(), STREAM_KEY_ENDPOINT, token, "stream.read")?;

    let json: serde_json::Value = serde_json::from_str(&body)
        .map_err(|_| "A resposta do Restream não trouxe streamKey.".to_string())?;
    match json["streamKey"].as_str().map(str::trim) {
        Some(key) if !key.is_empty() => Ok(key.to_string()),
        _ => Err("A resposta do Restream não trouxe streamKey.".into()),
    }
}

pub fn fetch_channels(token: &str) -> Result<Vec<RestreamChannel>, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Cole o token de acesso do Restream.".into());
    }

    let agent = agent();
    let channels_json = get_authorized(&agent, CHANNELS_ENDPOINT, token, "channels.read")?;

    // /v2/platforms é só enfeite: se falhar, os canais continuam listados com o fallback.
    let platforms_json = agent
        .get(PLATFORMS_ENDPOINT)
        .call()
        .ok()
        .and_then(|resp| resp.into_string().ok())
        .unwrap_or_default();

    parse_channels(&channels_json, &platforms_json)
}

pub fn parse_channels(
    channels_json: &str,
    platforms_json: &str,
) -> Result<Vec<RestreamChannel>, String> {
    const SEM_CANAIS: &str = "A resposta do Restream não trouxe os canais.";

    let json: serde_json::Value =
        serde_json::from_str(channels_json).map_err(|_| SEM_CANAIS.to_string())?;
    let items = json
        .get("channels")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| SEM_CANAIS.to_string())?;

    let platforms = platform_names(platforms_json);
    let mut channels = items
        .iter()
        .map(|item| {
            let platform_id = id_of(&item["platformId"]);
            let platform = platforms
                .iter()
                .find(|(id, _)| *id == platform_id)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| format!("Canal {platform_id}"));
            RestreamChannel {
                id: id_of(&item["id"]),
                platform_id,
                platform,
                display_name: item["displayName"].as_str().unwrap_or_default().to_string(),
                channel_url: item["channelUrl"].as_str().unwrap_or_default().to_string(),
            }
        })
        .collect::<Vec<_>>();

    channels.sort_by_cached_key(|c| (c.platform.to_lowercase(), c.display_name.to_lowercase()));
    Ok(channels)
}

fn id_of(value: &serde_json::Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
        .unwrap_or(0)
}

// Aceita tanto a lista crua quanto {"platforms": [...]}; JSON ruim vira lista vazia.
fn platform_names(json: &str) -> Vec<(u64, String)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let items = value
        .as_array()
        .or_else(|| value.get("platforms").and_then(serde_json::Value::as_array));
    let Some(items) = items else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|p| {
            let name = p["name"]
                .as_str()
                .or_else(|| p["displayName"].as_str())?
                .trim();
            (!name.is_empty()).then(|| (id_of(&p["id"]), name.to_string()))
        })
        .collect()
}

pub fn extract_key(texto: &str) -> Option<String> {
    let lines: Vec<&str> = texto
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

    for line in &lines {
        if let Some(key) = find_re_key(line) {
            return Some(key);
        }
    }

    lines
        .into_iter()
        .find(|line| !line.starts_with("rtmp://") && !line.starts_with("srt://"))
        .map(str::to_string)
}

// Primeira sequência "re_" seguida de 8+ caracteres alfanuméricos/underscore.
fn find_re_key(line: &str) -> Option<String> {
    let mut offset = 0;
    while let Some(pos) = line[offset..].find("re_") {
        let start = offset + pos;
        let key: String = line[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if key.len() >= 11 {
            return Some(key);
        }
        offset = start + 3;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{extract_key, parse_channels};

    #[test]
    fn chave_sozinha() {
        assert_eq!(extract_key("re_abc12345"), Some("re_abc12345".into()));
    }

    #[test]
    fn bloco_rtmp_com_chave() {
        let texto = "rtmp://live.restream.io/live\nre_abc12345";
        assert_eq!(extract_key(texto), Some("re_abc12345".into()));
    }

    #[test]
    fn espacos_e_crlf() {
        let texto = "  rtmp://live.restream.io/live\r\n  re_abc12345  \r\n";
        assert_eq!(extract_key(texto), Some("re_abc12345".into()));
    }

    #[test]
    fn vazio_ou_so_rtmp() {
        assert_eq!(extract_key(""), None);
        assert_eq!(extract_key("  \r\n\t "), None);
        assert_eq!(extract_key("rtmp://live.restream.io/live"), None);
        assert_eq!(extract_key("srt://live.restream.io:2010"), None);
    }

    #[test]
    fn fallback_sem_prefixo() {
        assert_eq!(extract_key("abc123xyz"), Some("abc123xyz".into()));
        assert_eq!(
            extract_key("rtmp://live.restream.io/live\nabc123xyz"),
            Some("abc123xyz".into())
        );
    }

    #[test]
    fn canais_juntam_nome_da_plataforma() {
        let canais = r#"{"channels":[
            {"id":1,"platformId":29,"channelUrl":"https://a","displayName":"Meu RTMP"},
            {"id":2,"platformId":3,"channelUrl":"https://b","displayName":"Twitch"}
        ]}"#;
        // id como string também é aceito
        let plataformas = r#"{"platforms":[
            {"id":"29","name":"Custom RTMP"},
            {"id":3,"name":"Twitch"}
        ]}"#;

        let out = parse_channels(canais, plataformas).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].platform, "Custom RTMP");
        assert_eq!(out[0].platform_id, 29);
        assert_eq!(out[0].channel_url, "https://a");
        assert_eq!(out[1].platform, "Twitch");
    }

    #[test]
    fn plataforma_desconhecida_usa_fallback() {
        let canais = r#"{"channels":[{"id":7,"platformId":999,"displayName":"X"}]}"#;
        let out = parse_channels(canais, r#"[{"id":29,"name":"Custom RTMP"}]"#).unwrap();
        assert_eq!(out[0].platform, "Canal 999");
    }

    #[test]
    fn plataformas_invalidas_nao_quebram() {
        let canais = r#"{"channels":[{"id":7,"platformId":999,"displayName":"X"}]}"#;
        for ruim in ["", "{", "null", "{}"] {
            let out = parse_channels(canais, ruim).unwrap();
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].platform, "Canal 999");
        }
    }

    #[test]
    fn canais_invalidos_dao_erro() {
        assert!(parse_channels("", "[]").is_err());
        assert!(parse_channels("nada", "[]").is_err());
        assert!(parse_channels(r#"{"erro":"x"}"#, "[]").is_err());
    }

    #[test]
    fn lista_vazia_nao_e_erro() {
        assert_eq!(parse_channels(r#"{"channels":[]}"#, "").unwrap(), vec![]);
    }

    #[test]
    fn ordena_por_plataforma_e_nome_ignorando_caixa() {
        let canais = r#"{"channels":[
            {"id":1,"platformId":1,"displayName":"b"},
            {"id":2,"platformId":2,"displayName":"A"},
            {"id":3,"platformId":1,"displayName":"A"}
        ]}"#;
        let plataformas = r#"[{"id":1,"name":"zeta"},{"id":2,"name":"Alfa"}]"#;
        let out = parse_channels(canais, plataformas).unwrap();
        let ordem: Vec<&str> = out.iter().map(|c| c.display_name.as_str()).collect();
        assert_eq!(ordem, ["A", "A", "b"]);
        assert_eq!(out[2].platform, "zeta");
    }
}
