//! Opt-in pre-native routing. No new record modes or decoder changes.
use crate::gate::{self, Features};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Base,
    Structure,
    Match,
    Raw,
}
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub route: Route,
    pub features: Option<Features>,
}
impl Plan {
    pub fn base() -> Self {
        Self {
            route: Route::Base,
            features: None,
        }
    }
}
const MIN: usize = 65536;
fn compressed_magic(d: &[u8]) -> bool {
    d.starts_with(&[0xff, 0xd8, 0xff]) || d.starts_with(b"\x89PNG\r\n\x1a\n")
}
/// Gate uses deterministic dispersed samples and existing approximate matcher.
/// Policy1 conservative, policy2 experimental larger ratio/speed tradeoff.
/// Calls existing gate exactly once; features can be reused for post-base gate.
#[allow(dead_code)]
pub fn plan(
    d: &[u8],
    h: &[u8],
    structured: bool,
    allow_match: bool,
    allow_raw: bool,
    policy: u8,
) -> Plan {
    plan_cached(d, h, structured, allow_match, allow_raw, policy, None)
}
pub fn plan_cached(
    d: &[u8],
    h: &[u8],
    structured: bool,
    allow_match: bool,
    allow_raw: bool,
    policy: u8,
    cached: Option<Features>,
) -> Plan {
    if policy == 0 || d.len() < MIN {
        return Plan::base();
    }
    if structured {
        return Plan {
            route: Route::Structure,
            features: None,
        };
    }
    if policy == 3 {
        return Plan::base();
    }
    if !allow_match && !allow_raw {
        return Plan::base();
    }
    let f = cached.unwrap_or_else(|| gate::features(d, h, d.len()));
    let route = if allow_match
        && if policy >= 4 {
            f.coverage >= if policy == 4 { 0.45 } else { 0.28 }
                && f.far >= if policy == 4 { 0.17 } else { 0.08 }
                && f.prediction <= if policy == 4 { 0.58 } else { 0.72 }
        } else if policy == 1 {
            f.coverage >= 0.55 && f.far >= 0.30 && f.prediction <= 0.42
        } else {
            f.coverage >= 0.40 && f.far >= 0.18 && f.prediction <= 0.55
        } {
        Route::Match
    } else if allow_raw
        && compressed_magic(d)
        && f.byte_entropy >= if policy == 1 { 7.965 } else { 7.94 }
        && f.coverage <= 0.01
        && f.far <= 0.005
        && f.prediction >= 0.94
    {
        Route::Raw
    } else {
        Route::Base
    };
    Plan {
        route,
        features: Some(f),
    }
}
/// Sample native compressor on 8 x 4KiB (32KiB total), not full BWT.
/// The sample is a ratio heuristic, not a mathematical lower bound.
pub fn sample(d: &[u8]) -> Vec<u8> {
    let width = 4096.min(d.len());
    let windows = 8.min(d.len() / width.max(1));
    if windows <= 1 {
        return d.to_vec();
    }
    let mut out = Vec::with_capacity(windows * width);
    for k in 0..windows {
        let p = (d.len() - width) * k / (windows - 1);
        out.extend_from_slice(&d[p..p + width]);
    }
    out
}
/// Whether successful candidate is far enough below sampled native ratio.
/// Native fallback remains mandatory on any weak estimate or sample error.
pub fn worth_probe(route: Route, actual: usize, n: usize, policy: u8) -> bool {
    if n < MIN || policy == 0 {
        return false;
    }
    let ar = actual as f64 / n as f64;
    match route {
        Route::Raw => true,
        Route::Structure => ar <= if policy == 1 { 0.72 } else { 0.85 },
        Route::Match => {
            ar <= if policy == 1 {
                0.48
            } else if policy == 5 {
                0.75
            } else {
                0.65
            }
        }
        Route::Base => false,
    }
}
pub fn confident(
    route: Route,
    actual: usize,
    n: usize,
    sample_size: usize,
    sample_len: usize,
    policy: u8,
) -> bool {
    if n < MIN || sample_size == 0 || sample_len > sample_size + 24 || policy == 0 {
        return false;
    }
    let sr = (sample_len.min(sample_size) as f64) / (sample_size as f64);
    let ar = actual as f64 / n as f64;
    match route {
        Route::Raw => sr >= if policy == 1 { 0.998 } else { 0.994 },
        Route::Structure => {
            ar <= if policy == 1 { 0.72 } else { 0.85 }
                && sr - ar >= if policy == 1 { 0.14 } else { 0.085 }
        }
        Route::Match => {
            ar <= if policy == 1 {
                0.48
            } else if policy == 5 {
                0.75
            } else {
                0.65
            } && sr - ar
                >= if policy == 1 {
                    0.18
                } else if policy == 5 {
                    0.26
                } else {
                    0.12
                }
        }
        Route::Base => false,
    }
}
pub fn post_try(plan: &Plan, d: &[u8], h: &[u8], best: usize, policy: u8) -> bool {
    if policy == 0 {
        return true;
    }
    if d.len() < MIN {
        return false;
    }
    if let Some(mut f) = plan.features {
        f.base = best as f64 / d.len() as f64;
        gate::decision(&f, policy)
    } else {
        gate::should_try_with_policy(d, h, best, policy)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds() {
        assert_eq!(plan(&[0; 64], &[], true, true, true, 2).route, Route::Base);
        assert_eq!(sample(&vec![0; 65536]).len(), 32768);
        assert!(!confident(Route::Structure, 100, 100000, 0, 0, 1));
        assert!(confident(Route::Match, 100, 100000, 32768, 20000, 1));
    }
    #[test]
    fn history() {
        let mut x = 7u64;
        let d: Vec<u8> = (0..262144)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        assert_eq!(plan(&d, &d, false, true, false, 2).route, Route::Match);
    }
}

// Higher rejection rate only for optional single-route profiles. Reuse feature
// sampling (no second indexing pass) and guard far-repeat evidence.
pub fn selected_try(plan: &Plan, d: &[u8], h: &[u8], best: usize, policy: u8, route: u8) -> bool {
    if route == 0 {
        return post_try(plan, d, h, best, policy);
    }
    if policy == 0 {
        return true;
    }
    if d.len() < MIN {
        return false;
    }
    let mut f = plan.features.unwrap_or_else(|| gate::features(d, h, best));
    f.base = best as f64 / d.len() as f64;
    if !gate::decision(&f, policy) {
        return false;
    }
    if route == 1 {
        return !(f.coverage < 0.21 && f.far < 0.05 && f.prediction > f.base + 0.025);
    }
    !(f.far < 0.08 && f.coverage < 0.40 && f.prediction > f.base - 0.015)
}
