//! Cadeia de filtros de áudio por canal, no estilo do OBS.
//!
//! O processamento é por amostra (sem alocação) e os coeficientes só são
//! recalculados em `FilterChain::update`, uma vez por tick do mixer.

use std::f32::consts::PI;

/// Um filtro configurável pela UI. Os campos não usados por um tipo ficam
/// guardados mesmo assim, para a lista sobreviver a trocas de tipo.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioFilter {
    pub kind: String,
    pub enabled: bool,
    pub gain_db: f32,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
    pub cutoff_hz: f32,
}

impl Default for AudioFilter {
    fn default() -> Self {
        Self {
            kind: "ganho".into(),
            enabled: true,
            gain_db: 0.0,
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 6.0,
            release_ms: 60.0,
            knee_db: 6.0,
            low_db: 0.0,
            mid_db: 0.0,
            high_db: 0.0,
            cutoff_hz: 80.0,
        }
    }
}

impl AudioFilter {
    /// Cria um filtro com os padrões do tipo (limites do OBS).
    pub fn of_kind(kind: &str) -> Self {
        let mut filter = Self::default();
        match kind {
            "ganho" | "polaridade" | "equalizador" | "passa_alta" => {
                filter.kind = kind.to_string();
            }
            "expansor" => {
                filter.kind = kind.to_string();
                filter.threshold_db = -40.0;
                filter.ratio = 2.0;
                filter.attack_ms = 10.0;
                filter.release_ms = 50.0;
            }
            "compressor" => {
                filter.kind = kind.to_string();
                filter.threshold_db = -18.0;
                filter.ratio = 4.0;
                filter.attack_ms = 6.0;
                filter.release_ms = 60.0;
                filter.gain_db = 0.0;
                filter.knee_db = 6.0;
            }
            "limitador" => {
                filter.kind = kind.to_string();
                filter.threshold_db = -6.0;
                filter.release_ms = 60.0;
            }
            _ => filter.kind = "ganho".into(),
        }
        filter
    }

    /// Nome legível em PT-BR (usado pela UI via `filter_label`).
    pub fn label(&self) -> &'static str {
        match self.kind.as_str() {
            "polaridade" => "Inverter polaridade",
            "expansor" => "Expansor",
            "compressor" => "Compressor",
            "limitador" => "Limitador",
            "equalizador" => "Equalizador de 3 bandas",
            "passa_alta" => "Passa-alta",
            _ => "Ganho",
        }
    }
}

/// Tipo compilado do estágio (a string já foi validada em `update`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Gain,
    Polarity,
    Expander,
    Compressor,
    Limiter,
    Eq,
    HighPass,
}

impl Kind {
    fn of(name: &str) -> Kind {
        match name {
            "polaridade" => Kind::Polarity,
            "expansor" => Kind::Expander,
            "compressor" => Kind::Compressor,
            "limitador" => Kind::Limiter,
            "equalizador" => Kind::Eq,
            "passa_alta" => Kind::HighPass,
            _ => Kind::Gain,
        }
    }
}

const MAX_STAGES: usize = 32;
const MAX_BANDS: usize = 3;

#[inline]
fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[inline]
fn level_db(level: f32) -> f32 {
    if level < 1e-6 {
        -120.0
    } else {
        20.0 * level.log10()
    }
}

/// Coeficiente de suavização de um polo para um tempo em ms.
#[inline]
fn coef_ms(ms: f32, sample_rate: f32) -> f32 {
    (-1.0 / (ms.max(0.1) * 0.001 * sample_rate)).exp()
}

/// Biquad direto (DF-II transposto), normalizado por a0.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    const IDENTITY: Biquad = Biquad {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn new(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        let inv = 1.0 / a0;
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
        }
    }

    /// Low shelf RBJ (Q convertido em inclinação S = 1).
    fn low_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        let a = db_to_gain(gain_db / 2.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() * 0.5 * std::f32::consts::SQRT_2;
        let sqrt_a = a.sqrt();
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos + 2.0 * sqrt_a * alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos - 2.0 * sqrt_a * alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos + 2.0 * sqrt_a * alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos);
        let a2 = (a + 1.0) + (a - 1.0) * cos - 2.0 * sqrt_a * alpha;
        Self::new(b0, b1, b2, a0, a1, a2)
    }

    /// High shelf RBJ (S = 1).
    fn high_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        let a = db_to_gain(gain_db / 2.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() * 0.5 * std::f32::consts::SQRT_2;
        let sqrt_a = a.sqrt();
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos + 2.0 * sqrt_a * alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos - 2.0 * sqrt_a * alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos + 2.0 * sqrt_a * alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos);
        let a2 = (a + 1.0) - (a - 1.0) * cos - 2.0 * sqrt_a * alpha;
        Self::new(b0, b1, b2, a0, a1, a2)
    }

    /// Peak (sino) RBJ.
    fn peak(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let a = db_to_gain(gain_db / 2.0);
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos;
        let a2 = 1.0 - alpha / a;
        Self::new(b0, b1, b2, a0, a1, a2)
    }

    /// Passa-alta RBJ de 2ª ordem.
    fn high_pass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * freq / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let b0 = (1.0 + cos) * 0.5;
        let b1 = -(1.0 + cos);
        let b2 = (1.0 + cos) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos;
        let a2 = 1.0 - alpha;
        Self::new(b0, b1, b2, a0, a1, a2)
    }

    #[inline]
    fn run(&self, z: &mut [f32; 2], x: f32) -> f32 {
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

/// Um estágio já compilado: coeficientes + estado dos envelopes e biquads.
#[derive(Clone, Copy)]
struct Stage {
    kind: Kind,
    gain: f32,      // ganho linear (Ganho) ou ganho de saída (Compressor)
    threshold: f32, // dB
    slope: f32,     // razão compilada da curva
    knee: f32,      // dB
    attack: f32,    // coeficiente de ataque do ganho
    release: f32,   // coeficiente de liberação do ganho e do detector
    bands: usize,
    coefs: [Biquad; MAX_BANDS],
    z: [[[f32; 2]; MAX_BANDS]; 2],
    level: f32, // envelope de pico (linear)
    env: f32,   // ganho suavizado em dB
}

const PASS: Stage = Stage {
    kind: Kind::Gain,
    gain: 1.0,
    threshold: 0.0,
    slope: 0.0,
    knee: 0.0,
    attack: 0.0,
    release: 0.0,
    bands: 0,
    coefs: [Biquad::IDENTITY; MAX_BANDS],
    z: [[[0.0; 2]; MAX_BANDS]; 2],
    level: 0.0,
    env: 0.0,
};

impl Stage {
    /// Interpola o ganho em dB por amostra; ataque ao reduzir, liberação ao voltar.
    #[inline]
    fn smooth_gain(&mut self, target: f32) -> f32 {
        let coef = if target < self.env {
            self.attack
        } else {
            self.release
        };
        self.env = target + (self.env - target) * coef;
        self.env
    }

    /// Detector de pico: ataque instantâneo e queda com o release configurado.
    #[inline]
    fn track_peak(&mut self, x: f32) {
        self.level = if x > self.level {
            x
        } else {
            x + (self.level - x) * self.release
        };
    }
}

/// Cadeia por canal. O estado dos estágios é reaproveitado entre ticks.
pub struct FilterChain {
    sample_rate: f32,
    stages: [Stage; MAX_STAGES],
    len: usize,
}

impl FilterChain {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            stages: [PASS; MAX_STAGES],
            len: 0,
        }
    }

    /// Atualiza coeficientes a partir da lista de filtros (uma vez por tick).
    pub fn update(&mut self, filters: &[AudioFilter]) {
        let sr = self.sample_rate;
        let mut count = 0;
        for filter in filters {
            if !filter.enabled || count >= MAX_STAGES {
                continue;
            }
            let kind = Kind::of(&filter.kind);
            // Equalizador com os três ganhos em 0 é pass-through.
            if kind == Kind::Eq
                && filter.low_db == 0.0
                && filter.mid_db == 0.0
                && filter.high_db == 0.0
            {
                continue;
            }
            let stage = &mut self.stages[count];
            if stage.kind != kind {
                *stage = PASS;
                stage.kind = kind;
            }
            match kind {
                Kind::Gain => stage.gain = db_to_gain(filter.gain_db),
                Kind::Polarity => {}
                Kind::Eq => {
                    stage.coefs[0] = Biquad::low_shelf(sr, 200.0, filter.low_db);
                    stage.coefs[1] = Biquad::peak(sr, 1000.0, 0.7, filter.mid_db);
                    stage.coefs[2] = Biquad::high_shelf(sr, 4000.0, filter.high_db);
                    stage.bands = MAX_BANDS;
                }
                Kind::HighPass => {
                    stage.coefs[0] = Biquad::high_pass(sr, filter.cutoff_hz, 0.707);
                    stage.bands = 1;
                }
                Kind::Expander => {
                    stage.threshold = filter.threshold_db;
                    stage.slope = (filter.ratio - 1.0).max(0.0);
                    stage.attack = coef_ms(filter.attack_ms, sr);
                    stage.release = coef_ms(filter.release_ms, sr);
                }
                Kind::Compressor => {
                    stage.threshold = filter.threshold_db;
                    stage.slope = 1.0 - 1.0 / filter.ratio.max(0.5);
                    stage.knee = filter.knee_db;
                    stage.attack = coef_ms(filter.attack_ms, sr);
                    stage.release = coef_ms(filter.release_ms, sr);
                    stage.gain = db_to_gain(filter.gain_db);
                }
                Kind::Limiter => {
                    stage.threshold = filter.threshold_db;
                    stage.attack = coef_ms(0.5, sr);
                    stage.release = coef_ms(filter.release_ms, sr);
                }
            }
            count += 1;
        }
        self.len = count;
    }

    /// Processa um frame estéreo na ordem da lista. `muted` zera a saída.
    pub fn process(&mut self, left: f32, right: f32, muted: bool) -> (f32, f32) {
        let mut l = left;
        let mut r = right;
        for index in 0..self.len {
            let stage = &mut self.stages[index];
            match stage.kind {
                // Ganho: multiplica os dois canais pelo ganho linear.
                Kind::Gain => {
                    l *= stage.gain;
                    r *= stage.gain;
                }
                // Polaridade: inverte a fase.
                Kind::Polarity => {
                    l = -l;
                    r = -r;
                }
                // Equalizador e passa-alta: biquads em série por canal.
                Kind::Eq | Kind::HighPass => {
                    for band in 0..stage.bands {
                        let biquad = stage.coefs[band];
                        l = biquad.run(&mut stage.z[0][band], l);
                        r = biquad.run(&mut stage.z[1][band], r);
                    }
                }
                // Expansor (gate): abaixo do limiar, atenua até 60 dB.
                Kind::Expander => {
                    stage.track_peak(l.abs().max(r.abs()));
                    let level = level_db(stage.level);
                    let target = if level < stage.threshold {
                        -((stage.threshold - level) * stage.slope).min(60.0)
                    } else {
                        0.0
                    };
                    let gain = db_to_gain(stage.smooth_gain(target));
                    l *= gain;
                    r *= gain;
                }
                // Compressor: reduz acima do limiar com joelho suave + ganho de saída.
                Kind::Compressor => {
                    stage.track_peak(l.abs().max(r.abs()));
                    let level = level_db(stage.level);
                    let over = level - stage.threshold;
                    let target = if stage.knee > 0.0
                        && over > -stage.knee * 0.5
                        && over < stage.knee * 0.5
                    {
                        -(stage.slope * (over + stage.knee * 0.5).powi(2) / (2.0 * stage.knee))
                    } else if over > 0.0 {
                        -stage.slope * over
                    } else {
                        0.0
                    };
                    let gain = db_to_gain(stage.smooth_gain(target)) * stage.gain;
                    l *= gain;
                    r *= gain;
                }
                // Limitador: teto fixo com ataque rápido e liberação configurada.
                Kind::Limiter => {
                    stage.track_peak(l.abs().max(r.abs()));
                    let level = level_db(stage.level);
                    let target = if level > stage.threshold {
                        stage.threshold - level
                    } else {
                        0.0
                    };
                    let gain = db_to_gain(stage.smooth_gain(target));
                    l *= gain;
                    r *= gain;
                }
            }
        }
        if muted {
            (0.0, 0.0)
        } else {
            (l, r)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// Roda um seno e devolve o pico da janela final.
    fn run_sine(chain: &mut FilterChain, freq: f32, amp: f32, secs: f32, tail: f32) -> f32 {
        let total = (secs * SR) as usize;
        let tail_start = total - (tail * SR) as usize;
        let mut peak = 0.0f32;
        for n in 0..total {
            let x = amp * (2.0 * PI * freq * n as f32 / SR).sin();
            let (l, _) = chain.process(x, x, false);
            if n >= tail_start {
                peak = peak.max(l.abs());
            }
        }
        peak
    }

    #[test]
    fn ganho_de_6db_dobra_amplitude() {
        let mut chain = FilterChain::new(SR);
        let mut filter = AudioFilter::of_kind("ganho");
        filter.gain_db = 6.02;
        chain.update(&[filter]);
        let peak = run_sine(&mut chain, 1000.0, 0.25, 0.2, 0.1);
        let ratio = peak / 0.25;
        assert!((ratio - 2.0).abs() < 0.1, "razão {ratio}");
    }

    #[test]
    fn polaridade_inverte() {
        let mut chain = FilterChain::new(SR);
        chain.update(&[AudioFilter::of_kind("polaridade")]);
        let (l, r) = chain.process(0.5, 0.5, false);
        assert!((l + 0.5).abs() < 1e-6 && (r + 0.5).abs() < 1e-6);
    }

    #[test]
    fn limitador_segura_o_teto() {
        let mut chain = FilterChain::new(SR);
        chain.update(&[AudioFilter::of_kind("limitador")]);
        let peak = run_sine(&mut chain, 1000.0, 1.0, 0.3, 0.1);
        assert!(peak <= 0.51, "pico {peak}");
    }

    #[test]
    fn compressor_reduz_acima_do_limiar() {
        let mut chain = FilterChain::new(SR);
        let mut filter = AudioFilter::of_kind("compressor");
        filter.threshold_db = -20.0;
        filter.ratio = 4.0;
        filter.knee_db = 0.0;
        chain.update(&[filter]);
        let peak = run_sine(&mut chain, 1000.0, 1.0, 0.4, 0.1);
        let db = 20.0 * peak.log10();
        assert!((-16.0..=-13.0).contains(&db), "saída {db} dBFS");
    }

    #[test]
    fn expansor_abaixa_abaixo_do_limiar() {
        let mut chain = FilterChain::new(SR);
        let mut filter = AudioFilter::of_kind("expansor");
        filter.threshold_db = -40.0;
        filter.ratio = 2.0;
        chain.update(&[filter]);
        // 20 dB abaixo do limiar: redução OBS = 20 * (ratio - 1) = 20 dB.
        let amp = db_to_gain(-60.0);
        let peak = run_sine(&mut chain, 1000.0, amp, 0.4, 0.1);
        let reduction = 20.0 * (peak / amp).log10();
        assert!(reduction <= -15.0, "redução {reduction} dB");
    }

    #[test]
    fn equalizador_neutro_com_ganhos_zero() {
        let mut chain = FilterChain::new(SR);
        chain.update(&[AudioFilter::of_kind("equalizador")]);
        for n in 0..1000 {
            let x = (n as f32 * 0.01).sin() * 0.5;
            let (l, r) = chain.process(x, x, false);
            assert!((l - x).abs() < 1e-3 && (r - x).abs() < 1e-3);
        }
    }

    #[test]
    fn filtro_desativado_e_ignorado() {
        let mut chain = FilterChain::new(SR);
        let mut filter = AudioFilter::of_kind("ganho");
        filter.gain_db = 20.0;
        filter.enabled = false;
        chain.update(&[filter]);
        let (l, r) = chain.process(0.3, -0.2, false);
        assert!((l - 0.3).abs() < 1e-6 && (r + 0.2).abs() < 1e-6);
    }

    #[test]
    fn of_kind_desconhecido_vira_ganho() {
        assert_eq!(AudioFilter::of_kind("vst").kind, "ganho");
    }

    #[test]
    fn serde_camel_case() {
        let json = serde_json::to_string(&AudioFilter::of_kind("compressor")).unwrap();
        for key in ["thresholdDb", "attackMs", "releaseMs", "gainDb", "kneeDb"] {
            assert!(json.contains(key), "faltou {key} em {json}");
        }
    }
}
