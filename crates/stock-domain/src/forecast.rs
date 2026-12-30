//! Statistical replenishment forecasting. Default methods are explainable
//! statistics that run locally; an LLM never produces the numbers.
//! Sparse history degrades confidence instead of fabricating precision.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    High,
    Medium,
    Low,
    None,
}
impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::None => "none",
        }
    }
}

pub fn confidence(history: &[f64]) -> Confidence {
    let nonzero = history.iter().filter(|v| **v > 0.0).count();
    match (history.len(), nonzero) {
        (0, _) | (_, 0) => Confidence::None,
        (n, nz) if n >= 24 && nz >= 18 => Confidence::High,
        (n, nz) if n >= 12 && nz >= 8 => Confidence::Medium,
        _ => Confidence::Low,
    }
}

/// Seasonal naive: next periods repeat the last season (monthly, season=12).
pub fn seasonal_naive(history: &[f64], horizon: usize, season: usize) -> Vec<f64> {
    if history.is_empty() {
        return vec![0.0; horizon];
    }
    if history.len() < season {
        let mean = history.iter().sum::<f64>() / history.len() as f64;
        return vec![mean; horizon];
    }
    let last = &history[history.len() - season..];
    (0..horizon).map(|i| last[i % season]).collect()
}

/// Holt's linear trend (ETS A,A,N) with fixed smoothing.
pub fn ets(history: &[f64], horizon: usize) -> Vec<f64> {
    if history.is_empty() {
        return vec![0.0; horizon];
    }
    if history.len() == 1 {
        return vec![history[0]; horizon];
    }
    let (alpha, beta) = (0.4, 0.1);
    let mut level = history[0];
    let mut trend = history[1] - history[0];
    for &y in &history[1..] {
        let prev = level;
        level = alpha * y + (1.0 - alpha) * (level + trend);
        trend = beta * (level - prev) + (1.0 - beta) * trend;
    }
    (1..=horizon)
        .map(|h| (level + trend * h as f64).max(0.0))
        .collect()
}

/// Croston's method for intermittent demand.
pub fn croston(history: &[f64], horizon: usize) -> Vec<f64> {
    let alpha = 0.2;
    let (mut size, mut interval, mut since) = (0.0, 1.0, 1.0);
    let mut seen = false;
    for &y in history {
        if y > 0.0 {
            if !seen {
                size = y;
                interval = since;
                seen = true;
            } else {
                size += alpha * (y - size);
                interval += alpha * (since - interval);
            }
            since = 1.0;
        } else {
            since += 1.0;
        }
    }
    let rate = if seen && interval > 0.0 {
        size / interval
    } else {
        0.0
    };
    vec![rate; horizon]
}

pub fn forecast(history: &[f64], horizon: usize) -> (Vec<f64>, Confidence, &'static str) {
    let conf = confidence(history);
    let nonzero_ratio = if history.is_empty() {
        0.0
    } else {
        history.iter().filter(|v| **v > 0.0).count() as f64 / history.len() as f64
    };
    if conf == Confidence::None {
        return (vec![0.0; horizon], conf, "none");
    }
    if nonzero_ratio < 0.5 {
        return (croston(history, horizon), conf, "croston");
    }
    if history.len() >= 24 {
        return (seasonal_naive(history, horizon, 12), conf, "seasonal-naive");
    }
    (ets(history, horizon), conf, "ets")
}

pub struct Backtest {
    pub mae: f64,
    pub mape: Option<f64>,
    pub predictions: Vec<f64>,
    pub actuals: Vec<f64>,
}

/// Train on history[..n-holdout], predict the last `holdout` periods.
pub fn backtest(history: &[f64], holdout: usize) -> Backtest {
    if history.len() <= holdout || holdout == 0 {
        return Backtest {
            mae: 0.0,
            mape: None,
            predictions: vec![],
            actuals: vec![],
        };
    }
    let (train, actuals) = history.split_at(history.len() - holdout);
    let (predictions, _, _) = forecast(train, holdout);
    let mae = predictions
        .iter()
        .zip(actuals)
        .map(|(p, a)| (p - a).abs())
        .sum::<f64>()
        / holdout as f64;
    let mape_terms: Vec<f64> = predictions
        .iter()
        .zip(actuals)
        .filter(|(_, a)| **a > 0.0)
        .map(|(p, a)| ((p - a) / a).abs())
        .collect();
    let mape = if mape_terms.is_empty() {
        None
    } else {
        Some(mape_terms.iter().sum::<f64>() / mape_terms.len() as f64)
    };
    Backtest {
        mae,
        mape,
        predictions,
        actuals: actuals.to_vec(),
    }
}

pub struct Suggestion {
    pub qty: f64,
    pub confidence: Confidence,
    pub reason: String,
}

pub fn replenishment(
    history: &[f64],
    on_hand: f64,
    in_transit: f64,
    lead_time_months: f64,
    safety_factor: f64,
) -> Suggestion {
    let (fc, conf, method) = forecast(history, 1);
    if conf == Confidence::None {
        return Suggestion {
            qty: 0.0,
            confidence: conf,
            reason: "no demand history; no forecast".into(),
        };
    }
    let monthly = fc[0];
    let need = monthly * lead_time_months * safety_factor;
    let qty = (need - on_hand - in_transit).max(0.0).ceil();
    Suggestion {
        qty,
        confidence: conf,
        reason: format!(
        "{method}: forecast {monthly:.1}/month x lead {lead_time_months} x safety {safety_factor} \
         - on hand {on_hand} - in transit {in_transit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seasonal_naive_repeats_last_year() {
        let h: Vec<f64> = (1..=24).map(|i| i as f64).collect();
        assert_eq!(seasonal_naive(&h, 3, 12), vec![13.0, 14.0, 15.0]);
    }
    #[test]
    fn croston_handles_intermittent() {
        let h = vec![0.0, 10.0, 0.0, 0.0, 10.0, 0.0, 0.0, 10.0];
        let f = croston(&h, 2);
        assert!(f[0] > 2.0 && f[0] < 6.0, "rate {}", f[0]);
    }
    #[test]
    fn backtest_reports_error() {
        let h = vec![100.0; 36];
        let bt = backtest(&h, 6);
        assert_eq!(bt.predictions.len(), 6);
        assert!(bt.mae < 1.0);
        assert_eq!(bt.mape, Some(0.0));
    }
    #[test]
    fn sparse_history_degrades() {
        assert_eq!(confidence(&[]), Confidence::None);
        assert_eq!(confidence(&[0.0, 0.0, 5.0]), Confidence::Low);
        let s = replenishment(&[], 10.0, 0.0, 1.0, 1.2);
        assert_eq!(s.qty, 0.0);
        assert_eq!(s.confidence, Confidence::None);
    }
    #[test]
    fn replenishment_math() {
        let h = vec![100.0; 24];
        let s = replenishment(&h, 50.0, 20.0, 1.0, 1.0);
        assert_eq!(s.qty, 30.0);
    }
}
