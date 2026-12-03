//! Wall-clock labels and monotonic task timing.
//!
//! A task ends when its worker and any native lease have finished, not when
//! the scanner emits its terminal event. Wall-clock adjustments never alter
//! elapsed duration.

use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone)]
pub(super) struct ScanTiming {
    started_at: SystemTime,
    started: Instant,
    finished: Option<(SystemTime, Duration)>,
}

impl ScanTiming {
    pub(super) fn start() -> Self {
        Self::start_at(SystemTime::now(), Instant::now())
    }

    fn start_at(wall: SystemTime, instant: Instant) -> Self {
        Self {
            started_at: wall,
            started: instant,
            finished: None,
        }
    }

    pub(super) fn token(&self) -> Instant {
        self.started
    }

    pub(super) fn is_running(&self) -> bool {
        self.finished.is_none()
    }

    pub(super) fn finish(&mut self) {
        self.finish_at(SystemTime::now(), Instant::now());
    }

    fn finish_at(&mut self, wall: SystemTime, instant: Instant) {
        if self.finished.is_none() {
            self.finished = Some((wall, instant.saturating_duration_since(self.started)));
        }
    }

    fn elapsed_at(&self, instant: Instant) -> Duration {
        self.finished.map_or_else(
            || instant.saturating_duration_since(self.started),
            |(_, elapsed)| elapsed,
        )
    }

    pub(super) fn labels(&self) -> Vec<String> {
        let elapsed = self.elapsed_at(Instant::now());
        let mut lines = vec![
            format!("任务开始：{}", wall_label(self.started_at)),
            format!(
                "{}：{}",
                if self.is_running() {
                    "已运行"
                } else {
                    "任务耗时"
                },
                duration_label(elapsed)
            ),
        ];
        if let Some((finished, _)) = self.finished {
            lines.push(format!("任务结束：{}", wall_label(finished)));
        }
        lines
    }
}

pub(super) fn wall_label(wall: SystemTime) -> String {
    jiff::Timestamp::try_from(wall)
        .map(|stamp| stamp.strftime("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|_| "系统时间不可表示".to_owned())
}

fn duration_label(elapsed: Duration) -> String {
    if elapsed.as_secs() == 0 {
        return format!("{} ms", elapsed.as_millis());
    }
    let seconds = elapsed.as_secs();
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_labels_include_date_and_do_not_depend_on_local_timezone() {
        let epoch = SystemTime::UNIX_EPOCH;
        assert_eq!(wall_label(epoch), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            wall_label(epoch + Duration::from_secs(86_400 + 61)),
            "1970-01-02 00:01:01 UTC"
        );
    }

    #[test]
    fn elapsed_is_monotonic_and_freezes_at_worker_completion() {
        let instant = Instant::now();
        let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(500);
        let mut timing = ScanTiming::start_at(wall, instant);
        assert_eq!(
            timing.elapsed_at(instant + Duration::from_secs(3)),
            Duration::from_secs(3)
        );
        // Wall time can move backwards while the worker is running.
        timing.finish_at(
            wall - Duration::from_secs(20),
            instant + Duration::from_secs(4),
        );
        assert!(!timing.is_running());
        timing.finish_at(wall, instant + Duration::from_secs(12));
        assert_eq!(
            timing.elapsed_at(instant + Duration::from_secs(99)),
            Duration::from_secs(4)
        );
        assert_eq!(timing.finished.unwrap().0, wall - Duration::from_secs(20));
    }

    #[test]
    fn elapsed_labels_keep_subsecond_and_long_tasks_readable() {
        assert_eq!(duration_label(Duration::from_millis(125)), "125 ms");
        assert_eq!(duration_label(Duration::from_secs(3661)), "01:01:01");
        assert_eq!(duration_label(Duration::from_secs(100 * 3600)), "100:00:00");
    }
}
