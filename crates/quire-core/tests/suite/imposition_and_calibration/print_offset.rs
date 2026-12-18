use super::ImpositionSpec;

#[test]
fn print_offset_defaults_to_zero_for_specs_saved_before_it_existed() {
    let mut json = serde_json::to_value(ImpositionSpec {
        back_offset_x_mm: 1.5,
        ..Default::default()
    })
    .expect("serialize");
    let fields = json.as_object_mut().unwrap();
    for key in ["print_offset_x_mm", "print_offset_y_mm"] {
        assert_eq!(fields.remove(key), Some(serde_json::json!(0.0)));
    }
    let old: ImpositionSpec = serde_json::from_value(json).expect("old spec loads");
    assert_eq!((old.print_offset_x_mm, old.print_offset_y_mm), (0.0, 0.0));
    assert_eq!(old.back_offset_x_mm, 1.5);
    assert_eq!(old.side_offset_mm(false), (0.0, 0.0));
    assert_eq!(old.side_offset_mm(true), (1.5, 0.0));
}
