// SPDX-License-Identifier: MPL-2.0
//! TLiveGauge 状态机，移植自 CrySirror crates/crysirror-livemaker/src/gauge.rs。

#[derive(Clone, Debug, Default)]
pub struct Gauge {
    pub fill: i64,
    pub loss: i64,
    accumulator: f64,
    hold_ms: u64,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Rise,
    Fall,
}

impl Gauge {
    pub fn settle(&mut self, value: i64) {
        *self = Self { fill: value, ..Self::default() };
    }

    pub fn change(&mut self, old: i64, value: i64, hold_ms: i64) {
        if value < old {
            self.fill = value;
            self.loss = old.saturating_sub(value);
            self.accumulator = self.loss as f64;
            self.hold_ms = hold_ms.max(0) as u64;
            self.phase = Phase::Fall;
        } else {
            self.loss = 0;
            self.accumulator = self.fill as f64;
            self.phase = Phase::Rise;
        }
    }

    pub fn playing(&self) -> bool {
        self.phase != Phase::Idle
    }

    pub fn tick(&mut self, target: i64, range: i64, delay: i64, dt: u64) {
        if !self.playing() {
            return;
        }
        if self.phase == Phase::Fall && self.hold_ms > 0 {
            self.hold_ms = self.hold_ms.saturating_sub(dt);
            return;
        }
        if delay <= 0 || range <= 0 {
            return self.settle(target);
        }
        let step = range as f64 * dt as f64 / delay as f64;
        if self.phase == Phase::Rise {
            self.accumulator += step;
            self.fill = self.accumulator.trunc() as i64;
            if self.fill >= target {
                self.settle(target);
            }
        } else {
            self.accumulator -= step;
            self.loss = self.accumulator.trunc() as i64;
            if self.loss <= 0 {
                self.settle(target);
            }
        }
    }
}
