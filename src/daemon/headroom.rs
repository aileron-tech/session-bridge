use super::Control;
use crate::usage::headroom::{Headroom, HeadroomView, decide, view};
use std::path::Path;

impl Control {
    pub(super) async fn observe_headroom(&self, folder: &Path, action: &str) {
        let headroom = self.headroom_for(folder).await;
        if !headroom.passes {
            let timestamp = super::now().map_or_else(
                |error| format!("unavailable ({error})"),
                |time| time.to_string(),
            );
            let thresholds = &headroom.thresholds;
            let reason = match (headroom.unknown, headroom.shortfalls) {
                (Some(error), _) => format!("headroom unknown: {error}"),
                (_, Some(shortfalls)) => shortfalls.join("; "),
                _ => "headroom unavailable".to_owned(),
            };
            eprintln!(
                "time={timestamp} version={} Resource check would refuse {action} in {}: {reason}; limits load={} cpu={} memory={} disk={}",
                env!("CARGO_PKG_VERSION"),
                folder.display(),
                thresholds.load_percent,
                thresholds.cpu_percent,
                thresholds.memory_available,
                thresholds.disk_free
            );
        }
    }

    pub(super) async fn headroom_for(&self, folder: &Path) -> HeadroomView {
        let thresholds = self.spawn_settings.lock().await.headroom.clone();
        let decision = match self.usage.headroom(folder).await {
            Ok(reading) => decide(reading, &thresholds),
            Err(error) => Headroom::Unknown(format!("{error:#}")),
        };
        view(decision, thresholds)
    }

    pub(super) async fn home_headroom(&self) -> HeadroomView {
        match self.homes.first() {
            Some(home) => self.headroom_for(home).await,
            None => self.unknown_headroom("Home folder unavailable").await,
        }
    }

    pub(super) async fn unknown_headroom(&self, reason: &str) -> HeadroomView {
        let thresholds = self.spawn_settings.lock().await.headroom.clone();
        view(Headroom::Unknown(reason.to_owned()), thresholds)
    }
}
