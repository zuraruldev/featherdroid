use super::*;
#[test]
fn rejects_overflow_empty_or_truncated_frames() {
    assert!(frame_range(480, 0, usize::MAX).is_err());
    assert!(frame_range(480, 270, FRAME + 518400).is_ok());
    assert!(frame_range(480, 270, FRAME + 518399).is_err());
    assert!(frame_range(0, 270, usize::MAX).is_err());
    assert!(frame_range(u32::MAX, u32::MAX, usize::MAX).is_err());
    assert!(frame_range(480, 270, 1024).is_err());
    assert_eq!(frame_range(640, 360, 64 << 20).unwrap().len(), 921600);
}
