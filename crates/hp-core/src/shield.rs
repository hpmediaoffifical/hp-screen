/*! © 2026 HP Media (hpvn.media) — HP Screen. Bảo lưu mọi quyền. HP không có đại lý khác, không hợp tác với đơn vị nào, mọi sao chép đều là vi phạm. */
//! When HP Screen's own windows must be kept out of captures.
//!
//! Windows cannot tell a recorder from a remote-control program (UltraViewer, AnyDesk,
//! TeamViewer...): a window left out of captures is also invisible to whoever controls the PC
//! remotely. So the windows are hidden only while HP Screen itself records or takes a picture.

#[derive(Debug, Default)]
pub struct Shield {
    recording: bool,
    grabs: u32,
}

impl Shield {
    pub const fn new() -> Self {
        Self { recording: false, grabs: 0 }
    }

    pub fn hidden(&self) -> bool {
        self.recording || self.grabs > 0
    }

    pub fn set_recording(&mut self, recording: bool) {
        self.recording = recording;
    }

    pub fn grab_started(&mut self) {
        self.grabs += 1;
    }

    pub fn grab_finished(&mut self) {
        self.grabs = self.grabs.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_visible_to_remote_control_when_nothing_is_captured() {
        assert!(!Shield::new().hidden());
    }

    #[test]
    fn hidden_for_the_whole_recording_even_when_a_picture_is_taken_meanwhile() {
        let mut s = Shield::new();
        s.set_recording(true);
        s.grab_started();
        s.grab_finished();
        assert!(s.hidden());
        s.set_recording(false);
        assert!(!s.hidden());
    }

    #[test]
    fn hidden_until_the_last_of_two_overlapping_pictures_is_done() {
        let mut s = Shield::new();
        s.grab_started();
        s.grab_started();
        s.grab_finished();
        assert!(s.hidden());
        s.grab_finished();
        assert!(!s.hidden());
    }

    #[test]
    fn a_recording_ending_during_a_picture_keeps_them_hidden_for_the_picture() {
        let mut s = Shield::new();
        s.set_recording(true);
        s.grab_started();
        s.set_recording(false);
        assert!(s.hidden());
    }
}
