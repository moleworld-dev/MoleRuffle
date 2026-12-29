//! 验证真实设备字体经 Ruffle 解析后能画出动态文本。含 Times New Roman
//! 的系统可用 MOLE_CJK_DEVICE_FONTS=0 做反向验证。
use moleruffle_core::MoleUiBackend;
use ruffle_core::backend::ui::{FontDefinition, UiBackend};
use ruffle_core::font::{FontFace, FontQuery, FontType};

#[test]
fn map_pet_and_friend_prompts_have_glyphs() {
    let ui = MoleUiBackend::with_system_fonts();
    for (name, bold, italic) in [
        ("Times New Roman", false, false),
        ("Arial", true, false),
        ("Tahoma", false, true),
        ("Microsoft YaHei", false, false),
        ("Helvetica Neue", false, false),
        ("Segoe UI", false, false),
        ("Trebuchet MS", false, false),
        ("Arial Narrow", true, false),
        ("Calibri", false, false),
        ("Arial Black", false, false),
        ("Comic Sans MS", true, false),
        ("Impact", false, false),
    ] {
        let query = FontQuery::new(FontType::Device, name.to_owned(), bold, italic);
        let mut seen = false;
        ui.load_device_font(&query, &mut |font| {
            let FontDefinition::FontFile {
                name: actual,
                is_bold,
                is_italic,
                data,
                index,
            } = font
            else {
                panic!("没有注册字体文件")
            };
            assert_eq!((actual.as_str(), is_bold, is_italic), (name, bold, italic));
            let face = FontFace::new(data, index).unwrap();
            for ch in "地图游戏任务拉姆物品申请好友洛克城堡大厅接受拒绝NPC…...".chars() {
                assert!(face.get_glyph(ch).is_some(), "{name} 缺少 {ch}");
            }
            seen = true;
        });
        assert!(seen);
    }
}
