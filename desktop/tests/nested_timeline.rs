//! 同一影片内，首帧同时放置两层子时间轴。外层不能在执行子帧时独占影片库。
use ruffle_core::{PlayerBuilder, limits::ExecutionLimit, tag_utils::SwfMovieData};

fn tag(dst: &mut Vec<u8>, code: u16, payload: &[u8]) {
    assert!(payload.len() < 63);
    dst.extend_from_slice(&((code << 6) | payload.len() as u16).to_le_bytes());
    dst.extend_from_slice(payload);
}

fn frame(dst: &mut Vec<u8>, child: Option<u8>) {
    if let Some(id) = child {
        // PlaceObject2，在深度 1 放置一个符号，使用单位变换。
        tag(dst, 26, &[6, 1, 0, id, 0, 0]);
    }
    tag(dst, 1, &[]);
    tag(dst, 0, &[]);
}

#[test]
fn nested_first_frame_releases_parent_library_borrow() {
    let mut data = b"FWS\x0a\0\0\0\0".to_vec();
    // 以缇为单位的舞台边界、每秒 24 帧、一帧。
    data.extend_from_slice(&[0x60, 0, 0x3e, 0x80, 0, 0x3e, 0x80, 0, 24, 1, 0]);
    tag(&mut data, 69, &[8, 0, 0, 0]);
    for id in 1..=2 {
        let mut sprite = vec![id, 0, 1, 0];
        frame(&mut sprite, (id == 2).then_some(1));
        tag(&mut data, 39, &sprite);
    }
    frame(&mut data, Some(2));
    let size = data.len() as u32;
    data[4..8].copy_from_slice(&size.to_le_bytes());
    let movie = SwfMovieData::from_data(&data, "file:///nested.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_movie(movie)
        .with_autoplay(true)
        .build();
    let mut p = player.lock().unwrap();
    assert!(p.preload(&mut ExecutionLimit::none()));
    p.run_frame();
    assert_eq!(p.current_frame(), Some(1));
}
