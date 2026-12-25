//! libadwaita'nın adlandırılmış renkleri: açık/koyu tablo ve Yaru vurgu renkleri.

const COMMON_LIGHT: &str = "
@define-color accent_fg_color white;
@define-color window_bg_color #fafafa; @define-color window_fg_color FG;
@define-color view_bg_color #ffffff; @define-color view_fg_color FG;
@define-color headerbar_bg_color #ffffff; @define-color headerbar_fg_color FG;
@define-color headerbar_shade_color rgba(0,0,0,0.12);
@define-color sidebar_bg_color #ebebeb; @define-color sidebar_fg_color rgba(0,0,0,0.8);
@define-color sidebar_shade_color rgba(0,0,0,0.07); @define-color sidebar_border_color rgba(0,0,0,0.07);
@define-color secondary_sidebar_bg_color #f3f3f3; @define-color secondary_sidebar_fg_color FG;
@define-color secondary_sidebar_border_color rgba(0,0,0,0.07);
@define-color card_bg_color #ffffff; @define-color card_fg_color FG; @define-color card_shade_color rgba(0,0,0,0.07);
@define-color dialog_bg_color #fafafa; @define-color dialog_fg_color FG;
@define-color popover_bg_color #ffffff; @define-color popover_fg_color FG; @define-color popover_shade_color rgba(0,0,0,0.07);
@define-color shade_color rgba(0,0,0,0.07); @define-color scrollbar_outline_color white;
@define-color destructive_fg_color white; @define-color success_fg_color white; @define-color error_fg_color white;
";
const COMMON_DARK: &str = "
@define-color accent_fg_color white;
@define-color window_bg_color WIN; @define-color window_fg_color FG;
@define-color view_bg_color #1e1e1e; @define-color view_fg_color FG;
@define-color headerbar_bg_color #303030; @define-color headerbar_fg_color FG;
@define-color headerbar_shade_color rgba(0,0,0,0.36);
@define-color sidebar_bg_color #303030; @define-color sidebar_fg_color white;
@define-color sidebar_shade_color rgba(0,0,0,0.25); @define-color sidebar_border_color rgba(0,0,0,0.36);
@define-color secondary_sidebar_bg_color #2a2a2a; @define-color secondary_sidebar_fg_color FG;
@define-color secondary_sidebar_border_color rgba(0,0,0,0.36);
@define-color card_bg_color rgba(255,255,255,0.08); @define-color card_fg_color FG; @define-color card_shade_color rgba(0,0,0,0.36);
@define-color dialog_bg_color #383838; @define-color dialog_fg_color FG;
@define-color popover_bg_color #383838; @define-color popover_fg_color FG; @define-color popover_shade_color rgba(0,0,0,0.25);
@define-color shade_color rgba(0,0,0,0.25); @define-color scrollbar_outline_color rgba(0,0,0,0.5);
@define-color destructive_fg_color white; @define-color success_fg_color white; @define-color error_fg_color white;
";

/// Yaru türevi: (ad, dolgu, koyu temada yazı, açık temada yazı).
const YARU: &[(&str, &str, &str, &str)] = &[
    ("bark", "#787859", "#9a9a77", "#757557"),
    ("blue", "#0073E5", "#369bff", "#0071e1"),
    ("magenta", "#B34CB3", "#c87ec8", "#b04bb0"),
    ("olive", "#4B8501", "#60aa01", "#498101"),
    ("prussiangreen", "#308280", "#3ea7a4", "#2f7f7d"),
    ("purple", "#7764D8", "#9b8de2", "#7562d7"),
    ("red", "#DA3450", "#e67588", "#d92f4c"),
    ("sage", "#657B69", "#889d8c", "#637967"),
    ("viridian", "#03875B", "#04ad75", "#038459"),
    ("", "#E95420", "#ed754b", "#ce4414"),
];

/// GTK tema adına göre renk tanımları.
pub fn defs(gtk_theme: &str, dark: bool) -> String {
    let t = gtk_theme.to_ascii_lowercase();
    let yaru = t.strip_prefix("yaru").map(|r| r.trim_end_matches("-dark").trim_start_matches('-').to_string());
    let mut s = if dark { COMMON_DARK } else { COMMON_LIGHT }.to_string();
    match yaru {
        Some(v) => {
            let a = YARU.iter().find(|y| y.0 == v).unwrap_or(&YARU[YARU.len() - 1]);
            s = s.replace("WIN", "#2c2c2c").replace("FG", if dark { "#f7f7f7" } else { "#3d3d3d" });
            s += &format!("@define-color accent_bg_color {}; @define-color accent_color {};", a.1, if dark { a.2 } else { a.3 });
            s += if dark {
                "@define-color destructive_bg_color #c7162b; @define-color destructive_color #ff7b63; @define-color success_bg_color #0e8420; @define-color success_color #5aed70; @define-color warning_color #fbc16a; @define-color error_bg_color #c7162b; @define-color error_color #ff7b63;"
            } else {
                "@define-color destructive_bg_color #d3273b; @define-color destructive_color #c7162b; @define-color success_bg_color #219e34; @define-color success_color #1b8553; @define-color warning_color #9c6e03; @define-color error_bg_color #d3273b; @define-color error_color #c7162b;"
            };
        }
        None => {
            s = s.replace("WIN", "#242424").replace("FG", if dark { "white" } else { "rgba(0,0,0,0.8)" });
            s += if dark {
                "@define-color accent_bg_color #3584e4; @define-color accent_color #78aeed; @define-color destructive_bg_color #c01c28; @define-color destructive_color #ff7b63; @define-color success_bg_color #26a269; @define-color success_color #8ff0a4; @define-color warning_color #f8e45c; @define-color error_bg_color #c01c28; @define-color error_color #ff7b63;"
            } else {
                "@define-color accent_bg_color #3584e4; @define-color accent_color #1c71d8; @define-color destructive_bg_color #e01b24; @define-color destructive_color #c01c28; @define-color success_bg_color #2ec27e; @define-color success_color #1b8553; @define-color warning_color #9c6e03; @define-color error_bg_color #e01b24; @define-color error_color #c01c28;"
            };
        }
    }
    s
}
