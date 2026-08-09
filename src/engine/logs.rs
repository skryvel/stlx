//! Where the game's diagnostic output will land.
//!
//! Computed from the environment rather than looked up in a wiki. Disabled
//! destinations are listed too, with `enabled: false`, so the report can say
//! "off" instead of staying silent — "there is no DXVK log" and "I did not
//! check" are different answers.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, LogTarget};

pub fn locate(input: &LaunchInput, appid: u64) -> (Vec<LogTarget>, Vec<EngineError>) {
    let env = |k: &str| input.env.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let home = env("HOME").unwrap_or("~").trim_end_matches('/').to_string();

    let mut targets = Vec::new();

    // Proton writes $PROTON_LOG_DIR/steam-<appid>.log, defaulting to $HOME.
    let proton_on = env("PROTON_LOG").is_some_and(|v| v != "0");
    let proton_dir = env("PROTON_LOG_DIR").unwrap_or(&home).trim_end_matches('/').to_string();
    targets.push(LogTarget {
        what: "proton".to_string(),
        path: format!("{proton_dir}/steam-{appid}.log"),
        enabled: proton_on,
    });

    targets.push(LogTarget {
        what: "wine".to_string(),
        path: env("WINE_LOG_DIR")
            .map(|d| format!("{}/wine.log", d.trim_end_matches('/')))
            .unwrap_or_else(|| "(stderr)".to_string()),
        enabled: env("WINEDEBUG").is_some() || env("STLWINEDEBUG").is_some(),
    });

    targets.push(LogTarget {
        what: "dxvk".to_string(),
        path: env("DXVK_LOG_PATH")
            .map(|d| d.trim_end_matches('/').to_string())
            .unwrap_or_else(|| "(next to the executable)".to_string()),
        // DXVK logs unless explicitly silenced.
        enabled: env("DXVK_LOG_LEVEL").is_none_or(|v| v != "none"),
    });

    targets.push(LogTarget {
        what: "vkd3d".to_string(),
        path: env("VKD3D_LOG_FILE")
            .or_else(|| env("STL_VKD3D_LOG_FILE"))
            .unwrap_or("(stderr)")
            .to_string(),
        enabled: env("VKD3D_DEBUG").is_some() || env("STL_VKD3D_DEBUG").is_some(),
    });

    (targets, Vec::new())
}
