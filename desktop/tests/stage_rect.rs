use ruffle_core::{PlayerBuilder, tag_utils::SwfMovieData};
use ruffle_render::backend::ViewportDimensions;

#[test]
fn native_controls_move_the_stage_and_its_hit_test_together() {
    let movie = SwfMovieData::from_data(
        include_bytes!("scene/Cycle.swf"),
        "file:///Cycle.swf".to_owned(),
        None,
        None,
    )
    .unwrap();
    let player = PlayerBuilder::new().with_movie(movie).build();
    let mut p = player.lock().unwrap();
    p.set_viewport_dimensions(ViewportDimensions {
        width: 1000,
        height: 600,
        scale_factor: 1.0,
    });
    let original = p.mutate_with_update_context(|c| c.stage.view_matrix());
    p.set_stage_content_rect(Some([0.1, 0.25, 0.5, 0.5]));
    let (small, inverse) =
        p.mutate_with_update_context(|c| (c.stage.view_matrix(), c.stage.inverse_view_matrix()));
    assert_eq!(small.a, original.a * 0.5);
    assert_eq!(small.d, original.d * 0.5);
    assert!((small.tx.to_pixels() - 100.0 - original.tx.to_pixels() * 0.5).abs() < 0.1);
    assert!((small.ty.to_pixels() - 150.0 - original.ty.to_pixels() * 0.5).abs() < 0.1);
    let identity = inverse * small;
    assert!((identity.a - 1.0).abs() < 0.001 && (identity.d - 1.0).abs() < 0.001);
    assert!(identity.tx.to_pixels().abs() < 0.1 && identity.ty.to_pixels().abs() < 0.1);
    for rect in [
        None,
        Some([0.8, 0.0, 0.5, 1.0]),
        Some([f64::NAN, 0.0, 1.0, 1.0]),
    ] {
        p.set_stage_content_rect(rect);
        assert_eq!(
            original,
            p.mutate_with_update_context(|c| c.stage.view_matrix())
        );
    }
}
