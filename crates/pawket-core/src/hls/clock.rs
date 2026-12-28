//! One timeline for a track cut into runs by discontinuities.
//!
//! After a discontinuity a playlist's timestamps may start anywhere: an
//! inserted ad counts from its own zero, and what follows it goes back to the
//! programme's clock. Joined as they are, players and FFmpeg guess at the
//! gaps. So every run after the first is moved to start where the pictures
//! before it end. Separate sound moves by exactly as much as the pictures of
//! the same run, because both count on the same clock, which keeps them in
//! step however uneven the runs' ends are.
//!
//! A track in one run passes through untouched.

use super::{mp4, ts};
use crate::{PawketError, Result};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Condvar, Mutex};

/// A run that starts this close to the end of the last one, in seconds, is
/// already on the same timeline and stays where it is.
const CONTINUES_WITHIN: f64 = 0.5;

/// How far each run of the pictures has moved, for the sound to follow.
#[derive(Debug, Default)]
pub(crate) struct Shifts {
    /// Seconds by run, and whether no more will come.
    known: Mutex<(Vec<f64>, bool)>,
    changed: Condvar,
}

impl Shifts {
    fn publish(&self, shifts: &[f64]) {
        let mut known = super::lock(&self.known);
        if shifts.len() > known.0.len() {
            known.0 = shifts.to_vec();
        }
        self.changed.notify_all();
    }

    /// Wait for the shift of `run`. Fails once none will come: pictures and
    /// sound that don't change clocks together are beyond this engine.
    fn wait(&self, run: usize) -> Result<f64> {
        let mut known = super::lock(&self.known);
        loop {
            if let Some(shift) = known.0.get(run) {
                return Ok(*shift);
            }
            if known.1 {
                return Err(PawketError::Unsupported);
            }
            known = self
                .changed
                .wait(known)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    pub(crate) fn close(&self) {
        super::lock(&self.known).1 = true;
        self.changed.notify_all();
    }
}

/// Where a track's clock stands, kept with its resume record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Mark {
    /// Seconds each run so far has moved.
    shifts: Vec<f64>,
    /// When the media so far ends, on the joined timeline.
    end: Option<f64>,
}

pub(crate) struct Clock {
    /// More than one run or init section: timestamps need looking at.
    active: bool,
    /// The pictures lead; separate sound follows them.
    follows: bool,
    pub shifts: Arc<Shifts>,
    pub(super) mark: Mark,
    tracks: Option<Vec<mp4::Track>>,
}

impl Clock {
    pub(crate) fn new(active: bool, follows: bool, shifts: Arc<Shifts>) -> Self {
        Self {
            active,
            follows,
            shifts,
            mark: Mark::default(),
            tracks: None,
        }
    }

    /// Go back to `mark`, for a file that starts with init section `init`.
    pub(super) fn restore(&mut self, mark: Mark, init: Option<&[u8]>) {
        self.tracks = init.and_then(mp4::tracks);
        self.mark = mark;
    }

    /// Take an init section. Whether to write it: only the first is needed,
    /// and later ones must describe the same tracks.
    pub(crate) fn init(&mut self, data: &[u8]) -> Result<bool> {
        if !self.active {
            return Ok(true);
        }
        let tracks = mp4::tracks(data).ok_or(PawketError::Unsupported)?;
        match &self.tracks {
            None => {
                self.tracks = Some(tracks);
                Ok(true)
            }
            Some(known) if *known == tracks => Ok(false),
            // An ad in another size or codec: no one track can hold both.
            Some(_) => Err(PawketError::Unsupported),
        }
    }

    /// Put a segment of `run` on the joined timeline.
    pub(crate) fn place(&mut self, run: usize, data: &mut [u8]) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        if self.tracks.is_some() {
            self.place_mp4(run, data)
        } else if ts::is_ts(data) {
            self.place_ts(run, data)
        } else {
            // Bare AAC or MP3 has no timestamps to move.
            Ok(())
        }
    }

    fn place_ts(&mut self, run: usize, data: &mut [u8]) -> Result<()> {
        let spans = ts::spans(data);
        let Some(span) = spans.video.or(spans.audio) else {
            return Ok(());
        };
        let ticks = |seconds: f64| (seconds * ts::RATE).round() as i64;
        let near = |value: i64, seconds: Option<f64>| {
            seconds.map_or(value, |end| ts::unwrap_near(value, ticks(end)))
        };
        let end = self.mark.end;
        let before = self.mark.shifts.last().copied().unwrap_or(0.0);
        let as_it_is = near(span.start + ticks(before), end) as f64 / ts::RATE;
        let shift = self.shift(run, span.start as f64 / ts::RATE, as_it_is)?;
        if shift != 0.0 {
            ts::shift(data, ticks(shift));
        }
        self.reach(near(span.end + ticks(shift), end) as f64 / ts::RATE);
        Ok(())
    }

    fn place_mp4(&mut self, run: usize, data: &mut [u8]) -> Result<()> {
        let tracks = self.tracks.clone().ok_or(PawketError::Unsupported)?;
        let fragments = mp4::fragments(data, &tracks).ok_or(PawketError::Unsupported)?;
        let lead = fragments
            .iter()
            .find(|f| tracks[f.track].is_video)
            .or(fragments.first())
            .map(|f| f.track);
        let Some(lead) = lead else {
            return Ok(());
        };
        let rate = f64::from(tracks[lead].timescale);
        let of_lead = || fragments.iter().filter(|f| f.track == lead);
        let start = of_lead().map(|f| f.start).min().unwrap_or(0) as f64 / rate;
        let end = of_lead().map(|f| f.start + f.ticks).max().unwrap_or(0) as f64 / rate;
        let before = self.mark.shifts.last().copied().unwrap_or(0.0);
        let shift = self.shift(run, start, start + before)?;
        if shift != 0.0 {
            let ticks: Vec<i64> = tracks
                .iter()
                .map(|track| (shift * f64::from(track.timescale)).round() as i64)
                .collect();
            mp4::shift(data, &fragments, &ticks).ok_or(PawketError::Unsupported)?;
        }
        self.reach(end + shift);
        Ok(())
    }

    /// Seconds to move a segment of `run` by. `start` is when it starts on
    /// its own clock, `as_it_is` when it would start with the last run's shift.
    fn shift(&mut self, run: usize, start: f64, as_it_is: f64) -> Result<f64> {
        if self.follows {
            let shift = self.shifts.wait(run)?;
            self.mark.shifts = vec![shift];
            return Ok(shift);
        }
        while self.mark.shifts.len() <= run {
            let shift = match (self.mark.shifts.last(), self.mark.end) {
                (None, _) | (_, None) => 0.0,
                (Some(before), Some(end)) if (as_it_is - end).abs() <= CONTINUES_WITHIN => *before,
                (Some(_), Some(end)) => end - start,
            };
            self.mark.shifts.push(shift);
        }
        self.shifts.publish(&self.mark.shifts);
        Ok(self.mark.shifts[run])
    }

    fn reach(&mut self, end: f64) {
        self.mark.end = Some(self.mark.end.map_or(end, |known| known.max(end)));
    }
}

#[cfg(test)]
mod tests {
    use super::super::mp4::tests::{init, segment};
    use super::super::ts::tests::packet;
    use super::*;

    fn picture(at: i64) -> Vec<u8> {
        [
            packet(256, 0xe0, at, None, b"picture"),
            packet(256, 0xe0, at + 3_000, None, b"picture"),
        ]
        .concat()
    }

    fn start_of(data: &[u8]) -> i64 {
        let spans = ts::spans(data);
        spans.video.or(spans.audio).unwrap().start
    }

    #[test]
    fn an_ad_between_two_halves_plays_without_a_gap() {
        let shifts = Arc::new(Shifts::default());
        let mut clock = Clock::new(true, false, shifts.clone());
        // Two pictures last 6000 ticks. The ad counts from its own start and
        // the second half goes on where the first left off.
        let mut starts = Vec::new();
        for (run, at) in [(0, 126_000), (1, 900_000), (1, 906_000), (2, 132_000)] {
            let mut data = picture(at);
            clock.place(run, &mut data).unwrap();
            starts.push(start_of(&data));
        }
        assert_eq!(starts, [126_000, 132_000, 138_000, 144_000]);
        // Sound 1000 ticks behind the pictures in every run stays so.
        let mut sound = Clock::new(true, true, shifts);
        let mut starts = Vec::new();
        for (run, at) in [(0, 127_000), (1, 901_000), (1, 907_000), (2, 133_000)] {
            let mut data = packet(257, 0xc0, at, None, b"sound");
            sound.place(run, &mut data).unwrap();
            starts.push(start_of(&data));
        }
        assert_eq!(starts, [127_000, 133_000, 139_000, 145_000]);
    }

    #[test]
    fn a_run_that_carries_on_is_left_alone_even_across_a_wrap() {
        let mut clock = Clock::new(true, false, Arc::default());
        for (run, at) in [(0, (1 << 33) - 6_000), (1, 900), (2, 6_900)] {
            let original = picture(at);
            let mut data = original.clone();
            clock.place(run, &mut data).unwrap();
            assert_eq!(data, original, "run {run}");
        }
    }

    #[test]
    fn mp4_runs_move_each_track_by_its_own_timescale() {
        let mut clock = Clock::new(true, false, Arc::default());
        let tracks = [(1, 90_000, b"vide"), (2, 48_000, b"soun")];
        let section = init(&tracks, 0, b"avc1");
        assert!(clock.init(&section).unwrap());
        assert!(!clock.init(&section).unwrap(), "written once");
        let other = init(&tracks, 0, b"hvc1");
        assert!(matches!(clock.init(&other), Err(PawketError::Unsupported)));
        let both = |video: u64, sound: u64| {
            [
                segment(1, video, true, &[90_000]),
                segment(2, sound, true, &[48_000]),
            ]
            .concat()
        };
        let mut first = both(0, 0);
        clock.place(0, &mut first).unwrap();
        assert_eq!(first, both(0, 0));
        // Ten minutes later on its own clock, it follows the first second.
        let mut second = both(600 * 90_000, 600 * 48_000);
        clock.place(1, &mut second).unwrap();
        assert_eq!(second, both(90_000, 48_000));
    }

    #[test]
    fn a_restored_clock_carries_on_the_same() {
        let play = |stop: usize| {
            let mut clock = Clock::new(true, false, Arc::default());
            let mut starts = Vec::new();
            for (at, (run, pts)) in [(0, 9_000), (1, 900_000), (1, 906_000), (2, 15_000)]
                .into_iter()
                .enumerate()
            {
                if at == stop {
                    let saved = serde_json::to_string(&clock.mark).unwrap();
                    clock = Clock::new(true, false, Arc::default());
                    clock.restore(serde_json::from_str(&saved).unwrap(), None);
                }
                let mut data = picture(pts);
                clock.place(run, &mut data).unwrap();
                starts.push(start_of(&data));
            }
            starts
        };
        for stop in 1..4 {
            assert_eq!(play(stop), play(usize::MAX), "stopped before {stop}");
        }
    }

    #[test]
    fn sound_stops_waiting_when_the_pictures_stop() {
        let shifts = Arc::new(Shifts::default());
        let mut sound = Clock::new(true, true, shifts.clone());
        let waiting =
            std::thread::spawn(move || sound.place(0, &mut packet(257, 0xc0, 0, None, b"sound")));
        shifts.close();
        assert!(waiting.join().unwrap().is_err());
    }
}
