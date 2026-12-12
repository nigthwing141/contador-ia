/// Tarifa por millón de tokens (USD) para estimar costo local sin depender de API externa.
#[derive(Debug, Clone, Copy)]
struct ModelRate {
    pattern: &'static str,
    input_per_m: f64,
    output_per_m: f64,
    cached_per_m: f64,
}

const RATES: &[ModelRate] = &[
    ModelRate {
        pattern: "gemini-2.5-pro",
        input_per_m: 1.25,
        output_per_m: 10.00,
        cached_per_m: 0.31,
    },
    ModelRate {
        pattern: "gemini-2.5-flash",
        input_per_m: 0.30,
        output_per_m: 2.50,
        cached_per_m: 0.075,
    },
    ModelRate {
        pattern: "gemini",
        input_per_m: 1.25,
        output_per_m: 10.00,
        cached_per_m: 0.31,
    },
    ModelRate {
        pattern: "claude-haiku",
        input_per_m: 0.80,
        output_per_m: 4.00,
        cached_per_m: 0.08,
    },
    ModelRate {
        pattern: "claude-sonnet",
        input_per_m: 3.00,
        output_per_m: 15.00,
        cached_per_m: 0.30,
    },
    ModelRate {
        pattern: "claude-opus",
        input_per_m: 15.00,
        output_per_m: 75.00,
        cached_per_m: 1.50,
    },
];

pub fn estimate_cost_usd(
    model_name: &str,
    input_tokens: i64,
    output_tokens: i64,
    cached_tokens: i64,
) -> f64 {
    let lower = model_name.to_ascii_lowercase();
    let rate = RATES
        .iter()
        .find(|r| lower.contains(r.pattern))
        .copied()
        .unwrap_or(ModelRate {
            pattern: "default",
            input_per_m: 1.25,
            output_per_m: 5.00,
            cached_per_m: 0.25,
        });

    let non_cached_input = (input_tokens - cached_tokens).max(0) as f64;
    let cached = cached_tokens.max(0) as f64;
    let output = output_tokens.max(0) as f64;

    ((non_cached_input * rate.input_per_m)
        + (cached * rate.cached_per_m)
        + (output * rate.output_per_m))
        / 1_000_000.0
}
