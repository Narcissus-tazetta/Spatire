use serde_json::{Value, json};
use std::time::Duration;

use spatire_core::api;
use spatire_core::store::Store;
use spatire_core::sys::space_ops::{self, MoveMethod};
use spatire_core::sys::{apps, ax, mission_control, private::private, skylight, windows};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("help");
    match command {
        "private" => {
            for (name, ok) in private().availability() {
                println!("{:<36} {}", name, if ok { "found" } else { "MISSING" });
            }
            let bridged = space_ops::bridged_available();
            println!(
                "{:<36} {}",
                "bridged operations",
                if bridged { "found" } else { "MISSING" }
            );
        }
        "spaces" => print(&skylight::managed_display_spaces()),
        "ax-windows" => {
            let pid: i32 = args
                .get(1)
                .and_then(|s| s.parse().ok())
                .expect("usage: ax-windows <pid> [max element id]");
            let max: u64 = args
                .get(2)
                .map_or(1000, |s| s.parse().expect("max element id"));
            println!("trusted: {}", ax::is_trusted());
            println!("-- AXWindows");
            for w in ax::windows(pid) {
                print_ax(&w);
            }
            println!("-- remote token scan");
            let started = std::time::Instant::now();
            let scan = ax::windows_by_remote_token(pid, max, max, &[]);
            for w in &scan.windows {
                print_ax(w);
            }
            println!(
                "({} windows, {:?}, complete: {})",
                scan.windows.len(),
                started.elapsed(),
                scan.complete
            );
        }
        "bridged-methods" => {
            for name in space_ops::bridged_operation_methods() {
                println!("{name}");
            }
            println!("symbols: {:?}", space_ops::bridged_function_symbols());
            println!("available: {}", space_ops::bridged_available());
        }
        "hotkeys" => {
            for n in 1..=16 {
                let id = space_ops::desktop_hot_key_id(n);
                println!(
                    "desktop {n:>2} (#{id}): {:?}",
                    space_ops::symbolic_hot_key(id)
                );
            }
        }
        "set-frame" => {
            let usage = "set-frame <pid> <window-id> <x> <y> <w> <h>";
            let pid: i32 = arg(&args, 1, usage);
            let window: u32 = arg(&args, 2, usage);
            let (x, y, w, h): (f64, f64, f64, f64) = (
                arg(&args, 3, usage),
                arg(&args, 4, usage),
                arg(&args, 5, usage),
                arg(&args, 6, usage),
            );
            let found = ax::windows_by_remote_token(
                pid,
                ax::BASE_ELEMENT_ID,
                ax::MAX_ELEMENT_ID,
                &[window],
            )
            .windows
            .into_iter()
            .find(|c| c.window_id == Some(window))
            .expect("window not found through AX");
            use objc2_core_foundation::{CGPoint, CGSize};
            println!(
                "size: {:?}",
                ax::set_size(
                    &found.element,
                    CGSize {
                        width: w,
                        height: h
                    }
                )
            );
            println!(
                "position: {:?}",
                ax::set_position(&found.element, CGPoint { x, y })
            );
            println!(
                "size: {:?}",
                ax::set_size(
                    &found.element,
                    CGSize {
                        width: w,
                        height: h
                    }
                )
            );
            println!("frame now: {:?}", ax::frame(&found.element));
        }
        "drag-test" => {
            // drag-test <x> <y> <tap: hid|session> <source: none|hid|combined>
            use objc2_core_graphics::*;
            let x: f64 = arg(&args, 1, "drag-test x y tap source");
            let y: f64 = arg(&args, 2, "drag-test x y tap source");
            let tap = match args.get(3).map(String::as_str) {
                Some("session") => CGEventTapLocation::SessionEventTap,
                _ => CGEventTapLocation::HIDEventTap,
            };
            let source = match args.get(4).map(String::as_str) {
                Some("hid") => CGEventSource::new(CGEventSourceStateID::HIDSystemState),
                Some("combined") => CGEventSource::new(CGEventSourceStateID::CombinedSessionState),
                _ => None,
            };
            let post = |kind: CGEventType, px: f64| {
                let e = CGEvent::new_mouse_event(
                    source.as_deref(),
                    kind,
                    objc2_core_foundation::CGPoint { x: px, y },
                    CGMouseButton::Left,
                )
                .unwrap();
                CGEvent::post(tap, Some(&e));
            };
            post(CGEventType::MouseMoved, x);
            std::thread::sleep(Duration::from_millis(50));
            post(CGEventType::LeftMouseDown, x);
            for i in 1..=20 {
                std::thread::sleep(Duration::from_millis(16));
                post(CGEventType::LeftMouseDragged, x + f64::from(i) * 3.0);
            }
            std::thread::sleep(Duration::from_millis(50));
            post(CGEventType::LeftMouseUp, x + 60.0);
        }
        "dock-reorder" => {
            use spatire_core::sys::dock_prefs;
            match args.get(1).map(String::as_str) {
                Some("off") => dock_prefs::turn_off_reordering().expect("turn off"),
                Some("reset") => dock_prefs::reset_reordering().expect("reset"),
                Some("restart") => dock_prefs::restart_dock().expect("restart"),
                _ => {}
            }
            println!("reorders desktops: {}", dock_prefs::reorders_desktops());
        }
        "mc-toggle" => {
            mission_control::toggle().expect("toggle Mission Control");
            println!(
                "open: {}",
                mission_control::wait_until_open(true, Duration::from_secs(3))
            );
        }
        "mc-move" => {
            // mc-move [--miss dx dy] <window-id> <desktop> [<window-id> <desktop> ...]
            let mut rest = &args[1..];
            let mut miss = objc2_core_foundation::CGPoint { x: 0.0, y: 0.0 };
            if rest.first().map(String::as_str) == Some("--miss") {
                miss.x = rest[1].parse().expect("dx");
                miss.y = rest[2].parse().expect("dy");
                rest = &rest[3..];
            }
            let desktops: Vec<u64> = skylight::displays()
                .iter()
                .flat_map(|d| d.spaces.iter())
                .filter(|s| s.kind == 0)
                .map(|s| s.id)
                .collect();
            let started = std::time::Instant::now();
            mission_control::open().expect("open Mission Control");
            println!("opened in {:?}", started.elapsed());
            for pair in rest.chunks(2) {
                let window: u32 = pair[0].parse().expect("window id");
                let number: usize = pair[1].parse().expect("desktop number");
                let target = desktops[number - 1];
                let pid = windows::all_window_info()
                    .into_iter()
                    .find(|w| w["kCGWindowNumber"].as_u64() == Some(u64::from(window)))
                    .and_then(|w| w["kCGWindowOwnerPID"].as_i64())
                    .expect("window not found") as i32;
                let one = std::time::Instant::now();
                let result = mission_control::carry_window_off_by(None, pid, window, target, miss);
                println!(
                    "{window} -> desktop {number}: {result:?} in {:?}, now on {:?}",
                    one.elapsed(),
                    skylight::spaces_for_window(window)
                );
            }
            mission_control::ensure_closed().expect("close Mission Control");
            println!("total {:?}", started.elapsed());
        }
        "window-flags" => {
            // window-flags <window-id>...: the window server's tags and attributes.
            let ids: Vec<u32> = args[1..]
                .iter()
                .map(|a| a.parse().expect("window id"))
                .collect();
            match skylight::window_flags(&ids) {
                Some(flags) => {
                    for id in ids {
                        match flags.get(&id) {
                            Some(f) => {
                                println!("{id}: tags {:#x} attributes {:#x}", f.tags, f.attributes)
                            }
                            None => println!("{id}: not answered"),
                        }
                    }
                }
                None => println!("functions missing"),
            }
        }
        "mc-dump" => {
            let opened = mission_control::mission_control_root().is_none();
            if opened {
                mission_control::toggle().unwrap();
                println!(
                    "opened: {}",
                    mission_control::wait_until_open(true, Duration::from_secs(3))
                );
            }
            let mut lines = Vec::new();
            match mission_control::mission_control_root() {
                Some(mc) => mission_control::dump(&mc, 0, 4, &mut lines),
                None => lines.push("no Mission Control tree".into()),
            }
            if opened {
                mission_control::toggle().unwrap();
                mission_control::wait_until_open(false, Duration::from_secs(3));
            }
            for line in lines {
                println!("{line}");
            }
        }
        "dock-children" => {
            let dock = ax::application(mission_control::dock_pid().expect("Dock pid"));
            if args.get(1).map(String::as_str) == Some("--toggle") {
                mission_control::toggle().unwrap();
                std::thread::sleep(Duration::from_millis(1500));
            }
            let mut lines = Vec::new();
            mission_control::dump(&dock, 0, 1, &mut lines);
            for line in lines {
                println!("{line}");
            }
        }
        "ax-dump" => {
            let pid: i32 = arg(&args, 1, "ax-dump <pid> [depth]");
            let depth: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(6);
            let mut lines = Vec::new();
            mission_control::dump(&ax::application(pid), 0, depth, &mut lines);
            for line in lines {
                println!("{line}");
            }
        }
        "add-desktop" => {
            let before = skylight::displays();
            let result = if args.get(1).map(String::as_str) == Some("bridged") {
                let display = before[0].display.clone();
                space_ops::create_desktop_bridged(&display, Duration::from_secs(2)).map(|_| ())
            } else {
                mission_control::add_desktops(None, 1)
            };
            std::thread::sleep(Duration::from_millis(500));
            let after = skylight::displays();
            println!(
                "result={result:?} spaces before={:?} after={:?}",
                before
                    .iter()
                    .map(|d| d.spaces.iter().map(|s| s.id).collect::<Vec<_>>())
                    .collect::<Vec<_>>(),
                after
                    .iter()
                    .map(|d| d.spaces.iter().map(|s| s.id).collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            );
        }
        "reorder-desktop" => {
            let usage = "reorder-desktop <space-id> <index>";
            let space: u64 = arg(&args, 1, usage);
            let index: usize = arg(&args, 2, usage);
            let (display, _) = skylight::locate(space).expect("no such Space");
            let started = std::time::Instant::now();
            let result = space_ops::move_desktop_bridged(
                space,
                &display.display,
                index,
                Duration::from_secs(1),
            );
            println!(
                "result={result:?} in {:?}, spaces now {:?}, current {}",
                started.elapsed(),
                skylight::locate(space).map(|(d, _)| d
                    .spaces
                    .iter()
                    .map(|s| (s.id, s.kind))
                    .collect::<Vec<_>>()),
                skylight::locate(space)
                    .map(|(d, _)| d.current)
                    .unwrap_or_default(),
            );
        }
        "set-minimized" => {
            let usage = "set-minimized <pid> <window-id> <true|false>";
            let pid: i32 = arg(&args, 1, usage);
            let window: u32 = arg(&args, 2, usage);
            let minimized: bool = arg(&args, 3, usage);
            let found = ax::windows_by_remote_token(
                pid,
                ax::BASE_ELEMENT_ID,
                ax::MAX_ELEMENT_ID,
                &[window],
            )
            .windows
            .into_iter()
            .find(|c| c.window_id == Some(window))
            .expect("window not found through AX");
            println!(
                "{:?}",
                ax::set_bool(&found.element, "AXMinimized", minimized)
            );
        }
        "ax-attrs" => {
            let pid: i32 = arg(&args, 1, "ax-attrs <pid> <window-id>");
            let window: u32 = arg(&args, 2, "ax-attrs <pid> <window-id>");
            let found = ax::windows_by_remote_token(
                pid,
                ax::BASE_ELEMENT_ID,
                ax::MAX_ELEMENT_ID,
                &[window],
            )
            .windows
            .into_iter()
            .find(|c| c.window_id == Some(window))
            .expect("window not found through AX");
            for name in ax::attribute_names(&found.element) {
                let value = ax::attribute(&found.element, &name)
                    .map(|v| spatire_core::sys::cf::to_json(&v).to_string())
                    .unwrap_or_else(|e| format!("{e:?}"));
                println!("{name} = {}", value.chars().take(160).collect::<String>());
            }
            if let Some(child) = args.get(3) {
                let sub = ax::attribute(&found.element, child)
                    .expect("no such attribute")
                    .downcast::<objc2_application_services::AXUIElement>()
                    .expect("not an element");
                println!("-- {child}");
                for name in ax::attribute_names(&sub) {
                    let value = ax::attribute(&sub, &name)
                        .map(|v| spatire_core::sys::cf::to_json(&v).to_string())
                        .unwrap_or_else(|e| format!("{e:?}"));
                    println!("{name} = {}", value.chars().take(160).collect::<String>());
                }
            }
        }
        "finder" => match spatire_core::sys::finder::windows() {
            Ok(list) => {
                for w in list {
                    println!("{w:?}");
                }
            }
            Err(e) => println!("error: {e}"),
        },
        "finder-open" => {
            // finder-open <path>: opens a Finder window and reports where and when it shows up.
            let path = args.get(1).expect("finder-open <path>");
            let visible = skylight::visible_spaces();
            let started = std::time::Instant::now();
            let id = spatire_core::sys::finder::open_window(path).expect("open failed");
            println!(
                "id={id} returned after {:?}, visible before={visible:?}",
                started.elapsed()
            );
            let mut cg = None;
            let mut in_ax = None;
            while started.elapsed() < Duration::from_secs(3) && (cg.is_none() || in_ax.is_none()) {
                let info = windows::all_window_info()
                    .into_iter()
                    .find(|w| w["kCGWindowNumber"].as_u64() == Some(u64::from(id)));
                if cg.is_none() && info.is_some() {
                    cg = Some(started.elapsed());
                }
                if in_ax.is_none()
                    && let Some(pid) = info.and_then(|w| w["kCGWindowOwnerPID"].as_i64())
                    && ax::windows(pid as i32)
                        .iter()
                        .any(|w| w.window_id == Some(id))
                {
                    in_ax = Some(started.elapsed());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            println!(
                "in window list after {cg:?}, in AX after {in_ax:?}, spaces={:?}, visible now={:?}",
                skylight::spaces_for_window(id),
                skylight::visible_spaces()
            );
        }
        "launch" => {
            // launch <bundle id>...: launches without activating and reports where windows appear.
            let ids: Vec<String> = args[1..].to_vec();
            let front = || {
                objc2_app_kit::NSWorkspace::sharedWorkspace()
                    .frontmostApplication()
                    .and_then(|a| a.bundleIdentifier())
                    .map(|b| b.to_string())
            };
            println!(
                "front before={:?} visible before={:?}",
                front(),
                skylight::visible_spaces()
            );
            let started = std::time::Instant::now();
            let pids = spatire_core::sys::apps::launch_all(&ids);
            println!("launch results after {:?}: {pids:?}", started.elapsed());
            let pids: Vec<i32> = pids.into_iter().flatten().collect();
            let mut last = String::new();
            while started.elapsed() < Duration::from_secs(12) {
                let rows: Vec<String> = windows::all_window_info()
                    .into_iter()
                    .filter(|w| {
                        w["kCGWindowLayer"].as_i64() == Some(0)
                            && pids.contains(&(w["kCGWindowOwnerPID"].as_i64().unwrap_or(0) as i32))
                            && w["kCGWindowBounds"]["Width"].as_f64().unwrap_or(0.0) >= 60.0
                            && w["kCGWindowBounds"]["Height"].as_f64().unwrap_or(0.0) >= 60.0
                    })
                    .map(|w| {
                        let id = w["kCGWindowNumber"].as_u64().unwrap_or(0) as u32;
                        format!(
                            "{id}:{}:{:?}",
                            w["kCGWindowName"].as_str().unwrap_or(""),
                            skylight::spaces_for_window(id)
                        )
                    })
                    .collect();
                let state = format!(
                    "finished={:?} front={:?} visible={:?} windows={rows:?}",
                    pids.iter()
                        .map(|p| spatire_core::sys::apps::finished_launching(*p))
                        .collect::<Vec<_>>(),
                    front(),
                    skylight::visible_spaces()
                );
                if state != last {
                    println!("{:>6.2}s {state}", started.elapsed().as_secs_f64());
                    last = state;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        "raise" => {
            // raise <pid> <window-id>: reports each step of ax::raise separately.
            let pid: i32 = arg(&args, 1, "raise <pid> <window-id>");
            let window: u32 = arg(&args, 2, "raise <pid> <window-id>");
            let found = ax::windows(pid)
                .into_iter()
                .find(|w| w.window_id == Some(window))
                .expect("window not on the current Space through AX");
            let app = ax::application(pid);
            println!(
                "AXFrontmost before={:?} set={:?}",
                ax::bool_attribute(&app, "AXFrontmost"),
                ax::set_bool(&app, "AXFrontmost", true)
            );
            println!("AXRaise={:?}", ax::perform(&found.element, "AXRaise"));
            println!(
                "AXMain set={:?}",
                ax::set_bool(&found.element, "AXMain", true)
            );
            println!("actions={:?}", ax::action_names(&found.element));
            std::thread::sleep(Duration::from_millis(300));
            println!(
                "AXFrontmost after={:?}",
                ax::bool_attribute(&app, "AXFrontmost")
            );
        }
        "cursor" => {
            let event = objc2_core_graphics::CGEvent::new(None).expect("CGEventCreate");
            println!("{:?}", objc2_core_graphics::CGEvent::location(Some(&event)));
        }
        "current" => {
            for d in skylight::displays() {
                println!("{} current={}", d.display, d.current);
            }
        }
        "switch" => {
            let space: u64 = arg(&args, 1, "switch <space-id> [sls|hotkey]");
            let method = args.get(2).map(String::as_str).unwrap_or("sls");
            let (display, number) = skylight::locate(space).expect("no such space");
            match method {
                "sls" => space_ops::switch_with_skylight(&display.display, space),
                "hotkey" => space_ops::switch_with_hot_key(number).expect("hot key switch failed"),
                other => panic!("unknown method {other}"),
            }
            std::thread::sleep(Duration::from_millis(800));
            let now = skylight::current_space(&display.display);
            println!("requested {space} (desktop {number}) via {method}: current is now {now}");
        }
        "move" => {
            let window: u32 = arg(
                &args,
                1,
                "move <window-id> <space-id> <bridged|drag|direct|compat>",
            );
            let space: u64 = arg(
                &args,
                2,
                "move <window-id> <space-id> <bridged|drag|direct|compat>",
            );
            let method = args.get(3).map(String::as_str).unwrap_or("bridged");
            let before = skylight::spaces_for_window(window);
            let result = match method {
                "direct" => space_ops::move_window(window, space, MoveMethod::Direct),
                "compat" => space_ops::move_window(window, space, MoveMethod::Compat),
                "bridged" => {
                    space_ops::move_windows_bridged(&[window], space, Duration::from_secs(1))
                        .and_then(|pending| {
                            if pending.is_empty() {
                                Ok(())
                            } else {
                                Err("did not land within 1 s".into())
                            }
                        })
                }
                "drag" => {
                    let info = windows::all_window_info()
                        .into_iter()
                        .find(|w| w["kCGWindowNumber"].as_u64() == Some(u64::from(window)))
                        .expect("no such window");
                    let pid = info["kCGWindowOwnerPID"]
                        .as_i64()
                        .expect("window has a pid") as i32;
                    let ax_window = ax::windows(pid)
                        .into_iter()
                        .find(|w| w.window_id == Some(window))
                        .expect("window is not on the current Space");
                    println!("raise: {:?}", ax::raise(pid, &ax_window.element));
                    std::thread::sleep(Duration::from_millis(300));
                    let frame = ax_window.frame.expect("window has a frame");
                    let point = ax::drag_handle(window, frame, apps::is_electron(pid))
                        .expect("no empty spot in the title bar");
                    println!("drag handle: {point:?}");
                    let (_, number) = skylight::locate(space).expect("no such space");
                    space_ops::move_with_drag(window, point, number).map_err(|e| format!("{e:?}"))
                }
                other => panic!("unknown method {other}"),
            };
            let landed = result.is_ok()
                && space_ops::wait_until_on_space(window, space, Duration::from_millis(1500));
            println!(
                "method={method} result={result:?} before={before:?} after={:?} landed={landed}",
                skylight::spaces_for_window(window)
            );
        }
        "windows" => print(&Value::Array(window_rows(
            args.iter().any(|a| a == "--all"),
        ))),
        "remove-test-desktop" => {
            let space: u64 = arg(&args, 1, "remove-test-desktop <space-id>");
            let (display, _) = skylight::locate(space).expect("no such Space");
            let display_id = (skylight::displays().len() > 1)
                .then(|| skylight::display_id_for_uuid(&display.display).expect("no display id"));
            match mission_control::remove_desktop(display_id, space) {
                Ok(()) => println!("removed Space {space}"),
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        "press-button" => {
            // press-button <pid> <title>: presses a button in any of the app's windows.
            let usage = "press-button <pid> <title>";
            let pid: i32 = arg(&args, 1, usage);
            let title = args.get(2).expect(usage);
            fn find(
                element: &objc2_application_services::AXUIElement,
                title: &str,
                depth: usize,
            ) -> Option<objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>>
            {
                for child in ax::elements_attribute(element, "AXChildren") {
                    if ax::string_attribute(&child, "AXRole").as_deref() == Some("AXButton")
                        && ax::string_attribute(&child, "AXTitle").as_deref() == Some(title)
                    {
                        return Some(child);
                    }
                    if depth > 0
                        && let Some(found) = find(&child, title, depth - 1)
                    {
                        return Some(found);
                    }
                }
                None
            }
            let app = ax::application(pid);
            let button = ax::elements_attribute(&app, "AXWindows")
                .iter()
                .find_map(|w| find(w, title, 5))
                .expect("no such button");
            println!("{:?}", ax::perform(&button, "AXPress"));
        }
        "press-menu" => {
            // press-menu <pid> <menu> <item>: presses an item of the app's main menu bar.
            let usage = "press-menu <pid> <menu> <item>";
            let pid: i32 = arg(&args, 1, usage);
            let (menu, item) = (args.get(2).expect(usage), args.get(3).expect(usage));
            let app = ax::application(pid);
            let bar = ax::elements_attribute(&app, "AXChildren")
                .into_iter()
                .find(|c| ax::string_attribute(c, "AXRole").as_deref() == Some("AXMenuBar"))
                .expect("no menu bar");
            let top = ax::elements_attribute(&bar, "AXChildren")
                .into_iter()
                .find(|c| ax::string_attribute(c, "AXTitle").as_deref() == Some(menu.as_str()))
                .expect("no such menu");
            let entry = ax::elements_attribute(&top, "AXChildren")
                .into_iter()
                .flat_map(|m| ax::elements_attribute(&m, "AXChildren"))
                .find(|c| ax::string_attribute(c, "AXTitle").as_deref() == Some(item.as_str()))
                .expect("no such item");
            println!("{:?}", ax::perform(&entry, "AXPress"));
        }
        "status-menu" => {
            // status-menu <pid> [open | press <title>]: lists the app's menu bar extra, or presses an item.
            let pid: i32 = arg(&args, 1, "status-menu <pid> [open]");
            let app = ax::application(pid);
            // The extras bar is the app's second AXMenuBar child; AXExtrasMenuBar has no value here.
            let bars: Vec<_> = ax::elements_attribute(&app, "AXChildren")
                .into_iter()
                .filter(|c| ax::string_attribute(c, "AXRole").as_deref() == Some("AXMenuBar"))
                .collect();
            let bar = bars.get(1).expect("no menu bar extra");
            for item in ax::elements_attribute(bar, "AXChildren") {
                println!("item {:?}", ax::string_attribute(&item, "AXTitle"));
                if args.get(2).map(String::as_str) == Some("open") {
                    println!("press: {:?}", ax::perform(&item, "AXPress"));
                    std::thread::sleep(Duration::from_millis(500));
                }
                for menu in ax::elements_attribute(&item, "AXChildren") {
                    for entry in ax::elements_attribute(&menu, "AXChildren") {
                        if args.get(2).map(String::as_str) == Some("press")
                            && ax::string_attribute(&entry, "AXTitle").as_deref()
                                == args.get(3).map(String::as_str)
                        {
                            println!("pressed: {:?}", ax::perform(&entry, "AXPress"));
                        }
                        println!(
                            "  {:?} enabled={:?}",
                            ax::string_attribute(&entry, "AXTitle"),
                            ax::bool_attribute(&entry, "AXEnabled")
                        );
                    }
                }
            }
        }
        "save" => {
            // save <name>: overwrites the preset of that name, or makes a new one.
            let name = args.get(1).unwrap_or_else(|| usage("save <preset name>"));
            let target = match preset_named(name) {
                Some(id) => api::SaveTarget::Preset { id },
                None => api::SaveTarget::NewPreset { name: name.clone() },
            };
            match api::save_current_layout(target) {
                Ok(s) => {
                    println!("saved {} desktop(s), {} window(s)", s.desktops, s.windows);
                    for w in s.warnings {
                        println!("warning: {w}");
                    }
                    if s.desktops_reorder_automatically {
                        println!(
                            "note: macOS rearranges desktops by most recent use, so their order will drift; \
                             `spatire dock-reorder off` turns that off"
                        );
                    }
                }
                Err(e) => fail(e),
            }
        }
        "saved" => {
            let Some(name) = args.get(1) else {
                for p in api::list_presets().unwrap_or_else(|e| fail(e)) {
                    println!("{:>3} {} (saved at {:?})", p.id, p.name, p.saved_at);
                }
                return;
            };
            let id = preset_named(name).unwrap_or_else(|| no_preset(name));
            let snapshot = Store::default_location()
                .load(id)
                .unwrap_or_else(|e| fail(e));
            for (d, display) in snapshot.displays.iter().enumerate() {
                println!("display {} {}", d + 1, display.uuid);
                for (i, space) in display.spaces.iter().enumerate() {
                    println!("  {:>2} {:?} {}", i + 1, space.kind, space.uuid);
                    for w in &space.windows {
                        let f = w.frame;
                        println!(
                            "       {} {:?} #{} {:.0},{:.0} {:.0}x{:.0}{}{}",
                            w.app_name,
                            w.title.as_deref().unwrap_or(""),
                            w.window_id,
                            f.x,
                            f.y,
                            f.width,
                            f.height,
                            if w.minimized { " minimized" } else { "" },
                            w.finder_path
                                .as_deref()
                                .map(|p| format!(" {p}"))
                                .unwrap_or_default(),
                        );
                    }
                }
            }
        }
        "restore" => {
            let name = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .unwrap_or_else(|| {
                    usage("restore <preset name> [--dry-run] [--no-finder] [--no-launch]")
                });
            let id = preset_named(name).unwrap_or_else(|| no_preset(name));
            match api::restore_preset(
                id,
                args.iter().any(|a| a == "--dry-run"),
                !args.iter().any(|a| a == "--no-finder"),
                !args.iter().any(|a| a == "--no-launch"),
            ) {
                Ok(r) => {
                    println!(
                        "created {} desktop(s), reordered {} desktop(s), launched {} app(s), reopened {} Finder window(s), moved {} window(s), placed {} window(s)",
                        r.created_desktops,
                        r.reordered_desktops,
                        r.launched_apps,
                        r.reopened_windows,
                        r.moved_windows,
                        r.placed_windows
                    );
                    for step in r.planned {
                        println!("plan: {step}");
                    }
                    for problem in r.problems {
                        println!("problem: {problem}");
                    }
                }
                Err(e) => fail(e),
            }
        }
        "settle" => {
            // settle [quiet seconds] [timeout seconds]: the wait automatic restores make at login.
            let quiet: u32 = args.get(1).map_or(5, |s| s.parse().expect("quiet seconds"));
            let timeout: u32 = args
                .get(2)
                .map_or(60, |s| s.parse().expect("timeout seconds"));
            let started = std::time::Instant::now();
            let settled = api::wait_for_windows_to_settle(quiet, timeout);
            println!("settled={settled} after {:?}", started.elapsed());
        }
        _ => {
            eprintln!(
                "usage: spatire <save <preset>|saved [preset]|restore <preset> [--dry-run] [--no-finder] [--no-launch]|settle [quiet] [timeout]|launch <bundle-id>...|private|spaces|windows [--all]|...>"
            );
            std::process::exit(2);
        }
    }
}

fn print_ax(w: &ax::AxWindow) {
    let spaces = w
        .window_id
        .map(skylight::spaces_for_window)
        .unwrap_or_default();
    println!(
        "wid={:?} spaces={:?} title={:?} role={:?}/{:?} minimized={:?} frame={:?}",
        w.window_id,
        spaces,
        w.title,
        w.role,
        w.subrole,
        w.minimized,
        w.frame
            .map(|f| (f.origin.x, f.origin.y, f.size.width, f.size.height))
    );
}

fn arg<T: std::str::FromStr>(args: &[String], index: usize, usage: &str) -> T {
    args.get(index)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            eprintln!("usage: spatire {usage}");
            std::process::exit(2)
        })
}

fn print(value: &Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).expect("JSON values always serialize")
    );
}

/// Layer-0 windows (ordinary app windows) with the Spaces they belong to. `--all` keeps every
/// layer, which includes menu bar items, the Dock and overlays.
fn window_rows(all_layers: bool) -> Vec<Value> {
    windows::all_window_info()
        .into_iter()
        .filter(|w| all_layers || w["kCGWindowLayer"].as_i64() == Some(0))
        .map(|w| {
            let id = w["kCGWindowNumber"].as_u64().unwrap_or(0) as u32;
            json!({
                "id": id,
                "pid": w["kCGWindowOwnerPID"],
                "owner": w["kCGWindowOwnerName"],
                "name": w.get("kCGWindowName"),
                "layer": w["kCGWindowLayer"],
                "bounds": w["kCGWindowBounds"],
                "onscreen": w.get("kCGWindowIsOnscreen"),
                "alpha": w["kCGWindowAlpha"],
                "spaces": skylight::spaces_for_window(id),
            })
        })
        .collect()
}

fn preset_named(name: &str) -> Option<u64> {
    api::list_presets()
        .unwrap_or_else(|e| fail(e))
        .into_iter()
        .find(|p| p.name == name.trim())
        .map(|p| p.id)
}

fn no_preset(name: &str) -> ! {
    eprintln!("error: no preset named {name}");
    std::process::exit(1);
}

fn usage(text: &str) -> ! {
    eprintln!("usage: spatire {text}");
    std::process::exit(2);
}

fn fail(error: spatire_core::error::SpatireError) -> ! {
    eprintln!("error: {error}");
    std::process::exit(1);
}
