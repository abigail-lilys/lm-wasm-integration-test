import pathlib
src = pathlib.Path('tests/l4_title_menu.rs').read_text(encoding='utf-8')
cut = src.index('#[test]\nfn title_menu_items_each_dispatch_without_blocking')
head = src[:cut]
body = r'''
#[test]
fn diag_load_menu_text() {
    let mut vm = new_vm();
    let mut at_menu = false;
    for _ in 0..40 {
        let raw = vm.step_session(6000, true).unwrap();
        let (status, ..) = status_of(&raw);
        match status.as_str() {
            "need_choice" => {
                at_menu = true;
                break;
            }
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            _ => {}
        }
    }
    assert!(at_menu);
    vm.choose("続きから").unwrap();
    let mut landed = String::new();
    for _ in 0..6 {
        let raw = vm.step_session(3000, true).unwrap();
        let (status, page, pc, v) = status_of(&raw);
        landed = format!("{status} {page} pc={pc} items={}", v["menu_items"]);
        match status.as_str() {
            "need_choice" | "blocked" | "halted" | "need_input" => break,
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            _ => {}
        }
    }
    println!("[DIAG] landed: {landed}");
    let objs = vm.session_objects().unwrap();
    let v: serde_json::Value = serde_json::from_str(&objs).unwrap();
    let names: Vec<String> = v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    println!("[DIAG] objects: {names:?}");
    let m = &v["ロードメニュー"];
    println!("[DIAG] ロードメニュー PR_TEXT = {}", m["PR_TEXT"]);
    println!("[DIAG] ロードメニュー PR_NAME = {} PR_PARENT = {}", m["PR_NAME"], m["PR_PARENT"]);
}
'''
pathlib.Path('tests/l4_load_menu_diag.rs').write_text(head + body, encoding='utf-8')
print('written tests/l4_load_menu_diag.rs')
