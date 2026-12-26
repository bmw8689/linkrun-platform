// Windows 发布态不要弹黑框
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    linkrun_platform_lib::run()
}
