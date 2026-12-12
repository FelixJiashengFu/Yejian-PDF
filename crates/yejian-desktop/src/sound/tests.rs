use super::{
    Cue, Soundscape,
    synth::{Cabin, Voice},
    transition,
};
use yejian_core::FlightStage::{Cruising, Descent, Takeoff};

#[test]
fn stages_play_once_and_a_diversion_is_not_an_arrival() {
    let departing = Some((Takeoff, false));
    let cruise = Some((Cruising, false));
    let approach = Some((Descent, false));
    let paused = Some((Cruising, true));
    assert_eq!(transition(None, departing, false), Some(Cue::Takeoff));
    assert_eq!(transition(departing, cruise, false), Some(Cue::Cruise));
    assert_eq!(transition(cruise, cruise, false), None);
    assert_eq!(transition(cruise, paused, false), Some(Cue::Pause));
    assert_eq!(transition(paused, cruise, false), Some(Cue::Resume));
    assert_eq!(transition(cruise, approach, false), Some(Cue::Approach));
    assert_eq!(transition(approach, None, true), Some(Cue::Landing));
    assert_eq!(transition(None, None, true), None);
    assert_eq!(transition(approach, None, false), None);
    assert_eq!(transition(None, paused, false), None); // QA preview
}

#[test]
fn mute_suppresses_all_cues_and_resynchronizes_flight() {
    let mut sound = Soundscape::default();
    let flying = Some((Cruising, false));
    for volume in [0.0, -1.0, f32::NAN] {
        sound.update(volume, true, flying, false);
        sound.play(Cue::Page);
        assert!(sound.last_page.is_none());
        assert_eq!(sound.flight, flying);
        assert_eq!(sound.cabin, 0.0);
        assert!(!sound.unavailable());
    }
}

#[test]
fn every_cue_is_audible_bounded_and_click_free() {
    for cue in Cue::ALL {
        let mut voice = Voice::new(cue, 48000.0);
        assert_eq!(voice.next(), Some([0.0, 0.0]));
        let mut peak = 0.0_f32;
        let mut last = [0.0; 2];
        while let Some(frame) = voice.next() {
            last = frame;
            for value in frame {
                assert!(value.is_finite());
                peak = peak.max(value.abs());
            }
        }
        assert!((0.035..0.5).contains(&peak), "{cue:?} peak {peak}");
        assert!(last.iter().all(|v| v.abs() < 0.0001));
    }
}

#[test]
fn cabin_is_soft_balanced_stereo() {
    let mut bed = Cabin::new(24000.0);
    let mut energy = 0.0;
    let mut side_power = 0.0;
    let mut dc = 0.0;
    for _ in 0..48000 {
        let [left, right] = bed.next();
        assert!(left.abs() < 0.3 && right.abs() < 0.3);
        energy += left * left;
        side_power += (left - right).powi(2);
        dc += left;
    }
    assert!((0.0001..0.003).contains(&(energy / 48000.0)));
    assert!((dc / 48000.0).abs() < 0.001);
    assert!(side_power > 0.05 * energy && side_power < energy);
}
