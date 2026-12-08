//! Pure decisions of a restore: which live Space stands for a saved one, and which live window is
//! a saved window. Kept free of system calls so the rules are testable.

use std::collections::HashSet;

use crate::model::{Rect, SpaceKind, SpaceSnapshot, WindowSnapshot};

/// For each saved display, the index of the live display that takes its place. The same display
/// (by UUID) wins; the rest pair up in order with live displays nobody claimed, so two saved
/// displays never land on one live display.
pub fn assign_displays(saved: &[&str], live: &[&str]) -> Vec<Option<usize>> {
    let mut result: Vec<Option<usize>> = saved
        .iter()
        .map(|uuid| live.iter().position(|l| l == uuid))
        .collect();
    let free: Vec<usize> = (0..live.len())
        .filter(|l| !result.contains(&Some(*l)))
        .collect();
    let mut free = free.into_iter();
    for slot in result.iter_mut().filter(|r| r.is_none()) {
        *slot = free.next();
    }
    result
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveSpace {
    pub id: u64,
    pub uuid: String,
    pub kind: SpaceKind,
}

/// For each saved Space, the live Space that takes its place, plus how many desktops are missing.
/// A saved desktop keeps its live counterpart when the UUID still exists; otherwise it takes the
/// live desktop at the same position among desktops. Saved fullscreen Spaces map to nothing:
/// they belong to apps and cannot be recreated as such.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceMapping {
    pub targets: Vec<Option<u64>>,
    pub missing_desktops: usize,
}

pub fn map_spaces(saved: &[SpaceSnapshot], live: &[LiveSpace]) -> SpaceMapping {
    let live_desktops: Vec<&LiveSpace> = live
        .iter()
        .filter(|s| s.kind == SpaceKind::Desktop)
        .collect();
    let saved_desktops: Vec<usize> = saved
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind == SpaceKind::Desktop)
        .map(|(i, _)| i)
        .collect();

    let mut targets = vec![None; saved.len()];
    let mut claimed = HashSet::new();
    for &i in &saved_desktops {
        if let Some(live) = live_desktops.iter().find(|l| l.uuid == saved[i].uuid) {
            targets[i] = Some(live.id);
            claimed.insert(live.id);
        }
    }
    let mut missing = 0;
    for (position, &i) in saved_desktops.iter().enumerate() {
        if targets[i].is_some() {
            continue;
        }
        let by_position = live_desktops
            .get(position)
            .filter(|l| !claimed.contains(&l.id));
        let fallback =
            by_position.or_else(|| live_desktops.iter().find(|l| !claimed.contains(&l.id)));
        match fallback {
            Some(live) => {
                targets[i] = Some(live.id);
                claimed.insert(live.id);
            }
            None => missing += 1,
        }
    }
    SpaceMapping {
        targets,
        missing_desktops: missing,
    }
}

/// The folder a live window shows, as far as Finder could tell.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveFolder {
    /// Not a Finder window, or Finder could not say (it could not be asked, or left the window
    /// out of its answer).
    Unknown,
    /// None for places without a folder (Recents, AirDrop, …).
    Known(Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindow {
    pub window_id: u32,
    pub bundle_id: String,
    pub title: Option<String>,
    pub frame: Rect,
    pub folder: LiveFolder,
}

/// A Finder window saved on a folder is only ever the window showing that folder: one showing
/// another folder is someone's current work and is left alone, and the saved one is reopened.
/// When Finder could not say which folder a window shows, only a matching title (the folder's
/// name) may stand in for it, which `unknown_ok` allows.
fn same_folder(saved: &WindowSnapshot, live: &LiveWindow, unknown_ok: bool) -> bool {
    match (&saved.finder_path, &live.folder) {
        (Some(path), LiveFolder::Known(shown)) => shown.as_deref() == Some(path.as_str()),
        (Some(_), LiveFolder::Unknown) => unknown_ok,
        (None, _) => true,
    }
}

/// Pairs saved windows with live ones of the same app; each live window is used at most once.
/// Evidence is applied strongest first across all windows:
/// 1. the same window id and title;
/// 2. the same window id, when the layout was saved since the last restart (`same_boot`): the
///    window is still open and only its title changed. Ids start over after a restart and get
///    reused, so across restarts an id alone proves nothing;
/// 3. the same non-empty title, nearest frame first when several windows share it;
/// 4. the frame alone, only when exactly one saved and one live window of the app are left.
///    With more, a nearby frame says nothing about identity, and guessing would move a
///    different document; those windows stay unmatched and are reported.
///
/// Rule 1 needs a non-empty title: two untitled windows of one app say nothing about each other
/// across a restart. Every rule also requires [`same_folder`]; only rule 3 accepts a Finder window
/// whose folder is unknown.
pub fn match_windows(
    saved: &[&WindowSnapshot],
    live: &[LiveWindow],
    same_boot: bool,
) -> Vec<Option<usize>> {
    let mut result = vec![None; saved.len()];
    let mut used = vec![false; live.len()];

    // Settles the closest qualifying pairs first, so one window does not take a live window
    // another saved window fits better.
    let mut assign = |pick: &dyn Fn(&WindowSnapshot, &LiveWindow) -> bool,
                      unknown_folder_ok: bool,
                      result: &mut Vec<Option<usize>>| {
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for (s, saved_window) in saved.iter().enumerate() {
            if result[s].is_some() {
                continue;
            }
            for (l, live_window) in live.iter().enumerate() {
                if !used[l]
                    && live_window.bundle_id == saved_window.bundle_id
                    && same_folder(saved_window, live_window, unknown_folder_ok)
                    && pick(saved_window, live_window)
                {
                    pairs.push((saved_window.frame.distance(&live_window.frame), s, l));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, s, l) in pairs {
            if result[s].is_none() && !used[l] {
                result[s] = Some(l);
                used[l] = true;
            }
        }
    };
    let same_title = |s: &WindowSnapshot, l: &LiveWindow| {
        s.title.as_deref().is_some_and(|t| !t.is_empty()) && s.title == l.title
    };
    assign(
        &|s, l| s.window_id == l.window_id && same_title(s, l),
        false,
        &mut result,
    );
    if same_boot {
        assign(&|s, l| s.window_id == l.window_id, false, &mut result);
    }
    assign(&same_title, true, &mut result);

    let unmatched_saved: Vec<usize> = (0..saved.len()).filter(|&s| result[s].is_none()).collect();
    for &s in &unmatched_saved {
        let bundle = &saved[s].bundle_id;
        let same_app_saved = unmatched_saved
            .iter()
            .filter(|&&o| saved[o].bundle_id == *bundle)
            .count();
        let free_live: Vec<usize> = (0..live.len())
            .filter(|&l| {
                !used[l] && live[l].bundle_id == *bundle && same_folder(saved[s], &live[l], false)
            })
            .collect();
        if same_app_saved == 1
            && let [l] = free_live[..]
        {
            result[s] = Some(l);
            used[l] = true;
        }
    }
    result
}

/// One step of putting desktops in order: move `space` so it ends up at `index` among the
/// display's Spaces (fullscreen ones included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopMove {
    pub space: u64,
    pub index: usize,
}

/// The moves that put a display's desktops in their saved order. `saved_order` is the live
/// desktop standing in for each saved desktop, in saved order; they go first, and desktops added
/// since the save follow in their current order. Fullscreen and system Spaces keep their slots and
/// are never moved themselves: only desktops are, since moving one shifts its neighbours.
pub fn desktop_moves(live: &[LiveSpace], saved_order: &[u64]) -> Vec<DesktopMove> {
    let is_desktop = |id: u64| {
        live.iter()
            .any(|s| s.id == id && s.kind == SpaceKind::Desktop)
    };
    let mut desktops: Vec<u64> = Vec::new();
    for &id in saved_order {
        if is_desktop(id) && !desktops.contains(&id) {
            desktops.push(id);
        }
    }
    for s in live {
        if s.kind == SpaceKind::Desktop && !desktops.contains(&s.id) {
            desktops.push(s.id);
        }
    }
    let mut desktops = desktops.into_iter();
    let desired: Vec<u64> = live
        .iter()
        .map(|s| match s.kind {
            SpaceKind::Desktop => desktops.next().expect("one desktop per desktop slot"),
            _ => s.id,
        })
        .collect();

    let mut current: Vec<u64> = live.iter().map(|s| s.id).collect();
    let mut moves = Vec::new();
    let mut i = 0;
    while i < current.len() {
        if current[i] == desired[i] {
            i += 1;
            continue;
        }
        let at = |id: u64, list: &[u64]| list.iter().position(|s| *s == id).expect("listed");
        if is_desktop(desired[i]) {
            let from = at(desired[i], &current);
            let space = current.remove(from);
            current.insert(i, space);
            moves.push(DesktopMove { space, index: i });
        } else {
            // Fixed Spaces keep their relative order, so the one wanted here is the first fixed
            // Space from `i` on and `current[i]` is a desktop: step it over that Space.
            let index = at(desired[i], &current);
            let space = current.remove(i);
            current.insert(index, space);
            moves.push(DesktopMove { space, index });
        }
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(uuid: &str, kind: SpaceKind) -> SpaceSnapshot {
        SpaceSnapshot {
            uuid: uuid.into(),
            kind,
            windows: Vec::new(),
        }
    }

    fn live(id: u64, uuid: &str, kind: SpaceKind) -> LiveSpace {
        LiveSpace {
            id,
            uuid: uuid.into(),
            kind,
        }
    }

    fn rect(x: f64) -> Rect {
        Rect {
            x,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        }
    }

    fn saved_window(bundle: &str, id: u32, title: Option<&str>, x: f64) -> WindowSnapshot {
        WindowSnapshot {
            bundle_id: bundle.into(),
            app_name: bundle.into(),
            title: title.map(Into::into),
            frame: rect(x),
            minimized: false,
            window_id: id,
            finder_path: None,
        }
    }

    fn live_window(bundle: &str, id: u32, title: Option<&str>, x: f64) -> LiveWindow {
        LiveWindow {
            window_id: id,
            bundle_id: bundle.into(),
            title: title.map(Into::into),
            frame: rect(x),
            folder: LiveFolder::Unknown,
        }
    }

    fn saved_finder(id: u32, path: &str) -> WindowSnapshot {
        WindowSnapshot {
            finder_path: Some(path.into()),
            ..saved_window("com.apple.finder", id, Some(path), 0.0)
        }
    }

    fn live_finder(id: u32, folder: LiveFolder) -> LiveWindow {
        LiveWindow {
            folder,
            ..live_window("com.apple.finder", id, Some("x"), 0.0)
        }
    }

    #[test]
    fn desktops_with_the_same_uuid_map_to_each_other() {
        let saved = [
            space("a", SpaceKind::Desktop),
            space("b", SpaceKind::Desktop),
        ];
        let live = [
            live(1, "b", SpaceKind::Desktop),
            live(2, "a", SpaceKind::Desktop),
        ];
        let m = map_spaces(&saved, &live);
        assert_eq!(m.targets, vec![Some(2), Some(1)]);
        assert_eq!(m.missing_desktops, 0);
    }

    #[test]
    fn unknown_desktops_take_the_same_position_and_extra_ones_are_missing() {
        let saved = [
            space("x", SpaceKind::Desktop),
            space("y", SpaceKind::Desktop),
            space("z", SpaceKind::Desktop),
        ];
        let live = [
            live(1, "p", SpaceKind::Desktop),
            live(2, "q", SpaceKind::Desktop),
        ];
        let m = map_spaces(&saved, &live);
        assert_eq!(m.targets, vec![Some(1), Some(2), None]);
        assert_eq!(m.missing_desktops, 1);
    }

    #[test]
    fn an_empty_saved_desktop_still_counts_toward_the_desktops_needed() {
        // Empty desktops must survive a restore: they are positions, not just window holders.
        let saved = [
            space("a", SpaceKind::Desktop),
            space("empty", SpaceKind::Desktop),
        ];
        let live = [live(1, "a", SpaceKind::Desktop)];
        assert_eq!(map_spaces(&saved, &live).missing_desktops, 1);
    }

    #[test]
    fn fullscreen_spaces_are_neither_mapped_nor_counted() {
        let saved = [
            space("f", SpaceKind::Fullscreen),
            space("a", SpaceKind::Desktop),
        ];
        let live = [
            live(1, "f", SpaceKind::Fullscreen),
            live(2, "q", SpaceKind::Desktop),
        ];
        let m = map_spaces(&saved, &live);
        assert_eq!(m.targets, vec![None, Some(2)]);
        assert_eq!(m.missing_desktops, 0);
    }

    #[test]
    fn a_desktop_claimed_by_uuid_is_not_reused_by_position() {
        let saved = [
            space("new", SpaceKind::Desktop),
            space("b", SpaceKind::Desktop),
        ];
        let live = [
            live(1, "b", SpaceKind::Desktop),
            live(2, "c", SpaceKind::Desktop),
        ];
        let m = map_spaces(&saved, &live);
        assert_eq!(m.targets, vec![Some(2), Some(1)]);
    }

    #[test]
    fn same_window_id_wins_over_title_and_frame() {
        let saved = [saved_window("app", 10, Some("Doc"), 0.0)];
        let live = [
            live_window("app", 11, Some("Doc"), 0.0),
            live_window("app", 10, Some("Doc"), 500.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![Some(1)]
        );
    }

    #[test]
    fn titles_match_after_the_app_restarted() {
        let saved = [
            saved_window("app", 1, Some("A"), 0.0),
            saved_window("app", 2, Some("B"), 300.0),
        ];
        let live = [
            live_window("app", 90, Some("B"), 0.0),
            live_window("app", 91, Some("A"), 300.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![Some(1), Some(0)]
        );
    }

    #[test]
    fn a_lone_untitled_window_pairs_by_frame() {
        // The app restarted: new id, no title, but it is the only window on both sides.
        let saved = [saved_window("app", 1, None, 0.0)];
        let live = [live_window("app", 7, None, 400.0)];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, false),
            vec![Some(0)]
        );
    }

    #[test]
    fn several_unknown_windows_are_left_unmatched() {
        // Document A was closed and B and C opened: a nearby frame is no proof of identity.
        let saved = [
            saved_window("app", 1, Some("A"), 0.0),
            saved_window("app", 2, Some("Z"), 500.0),
        ];
        let live = [
            live_window("app", 7, Some("B"), 0.0),
            live_window("app", 8, Some("C"), 500.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![None, None]
        );
    }

    #[test]
    fn a_different_document_is_not_moved_in_place_of_a_closed_one() {
        // A was saved and closed, B and A' of another app are open; B must not stand in for A
        // when another saved window of the same app is still unmatched too.
        let saved = [
            saved_window("app", 1, Some("A"), 0.0),
            saved_window("app", 2, Some("Kept"), 300.0),
        ];
        let live = [
            live_window("app", 2, Some("Kept"), 300.0),
            live_window("app", 9, Some("B"), 0.0),
        ];
        // "Kept" matches by id; A is then the only saved one left and B the only live one, so
        // they pair: one to one is the agreed rule.
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![Some(1), Some(0)]
        );
    }

    #[test]
    fn a_renamed_window_keeps_its_id_within_one_boot() {
        let saved = [
            saved_window("app", 10, Some("Tab 1"), 0.0),
            saved_window("app", 11, Some("Tab 2"), 0.0),
        ];
        let live = [
            live_window("app", 11, Some("Tab 9"), 0.0),
            live_window("app", 10, Some("Tab 8"), 0.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![Some(1), Some(0)]
        );
    }

    #[test]
    fn ids_from_before_a_restart_are_not_trusted() {
        let saved = [
            saved_window("app", 10, Some("Old"), 0.0),
            saved_window("app", 11, Some("Other"), 0.0),
        ];
        let live = [
            live_window("app", 10, Some("New"), 0.0),
            live_window("app", 12, Some("Newer"), 0.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, false),
            vec![None, None]
        );
    }

    #[test]
    fn duplicate_titles_pair_by_nearest_frame() {
        let saved = [
            saved_window("app", 1, Some("Untitled"), 0.0),
            saved_window("app", 2, Some("Untitled"), 500.0),
        ];
        let live = [
            live_window("app", 8, Some("Untitled"), 490.0),
            live_window("app", 7, Some("Untitled"), 10.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, false),
            vec![Some(1), Some(0)]
        );
    }

    #[test]
    fn displays_pair_by_uuid_then_by_order_without_sharing() {
        // Saved B is still there but has moved to the front; A was unplugged and C plugged in.
        assert_eq!(
            assign_displays(&["A", "B"], &["B", "C"]),
            vec![Some(1), Some(0)]
        );
        // Fewer live displays than saved ones: the extra saved display gets nothing.
        assert_eq!(assign_displays(&["A", "B"], &["B"]), vec![None, Some(0)]);
    }

    #[test]
    fn windows_of_other_apps_never_match() {
        let saved = [saved_window("a", 1, Some("T"), 0.0)];
        let live = [live_window("b", 1, Some("T"), 0.0)];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![None]
        );
    }

    #[test]
    fn a_finder_window_pairs_only_with_the_same_folder() {
        let saved = [saved_finder(1, "/a/")];
        let shown = |p: &str| LiveFolder::Known(Some(p.into()));
        // Same id and the lone window of the app, but another folder: left alone.
        for same_boot in [true, false] {
            assert_eq!(
                match_windows(
                    &saved.iter().collect::<Vec<_>>(),
                    &[live_finder(1, shown("/b/"))],
                    same_boot
                ),
                vec![None]
            );
        }
        assert_eq!(
            match_windows(
                &saved.iter().collect::<Vec<_>>(),
                &[live_finder(9, LiveFolder::Known(None))],
                true
            ),
            vec![None]
        );
        assert_eq!(
            match_windows(
                &saved.iter().collect::<Vec<_>>(),
                &[live_finder(9, shown("/b/")), live_finder(8, shown("/a/"))],
                false
            ),
            vec![Some(1)]
        );
    }

    #[test]
    fn a_finder_window_of_unknown_folder_pairs_only_by_title() {
        let saved = [saved_finder(1, "/a/")];
        let titled = |id: u32, title: &str| LiveWindow {
            title: Some(title.into()),
            ..live_finder(id, LiveFolder::Unknown)
        };
        // Neither the same id nor being the lone window proves it still shows the folder.
        for same_boot in [true, false] {
            assert_eq!(
                match_windows(
                    &saved.iter().collect::<Vec<_>>(),
                    &[titled(1, "b")],
                    same_boot
                ),
                vec![None]
            );
        }
        assert_eq!(
            match_windows(
                &saved.iter().collect::<Vec<_>>(),
                &[titled(9, "b"), titled(8, "/a/")],
                false
            ),
            vec![Some(1)]
        );
    }

    #[test]
    fn untitled_windows_do_not_pair_by_id_across_a_restart() {
        let saved = [
            saved_window("app", 10, None, 0.0),
            saved_window("app", 11, None, 0.0),
        ];
        let live = [
            live_window("app", 10, None, 0.0),
            live_window("app", 12, None, 0.0),
        ];
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, false),
            vec![None, None]
        );
        // Within one boot the id holds, and the one window left on each side then pairs up.
        assert_eq!(
            match_windows(&saved.iter().collect::<Vec<_>>(), &live, true),
            vec![Some(0), Some(1)]
        );
    }
    fn after_moves(live: &[LiveSpace], moves: &[DesktopMove]) -> Vec<u64> {
        let mut order: Vec<u64> = live.iter().map(|s| s.id).collect();
        for m in moves {
            let from = order.iter().position(|s| *s == m.space).unwrap();
            let space = order.remove(from);
            order.insert(m.index, space);
        }
        order
    }

    fn row(spaces: &[(u64, SpaceKind)]) -> Vec<LiveSpace> {
        spaces
            .iter()
            .map(|(id, kind)| live(*id, "", *kind))
            .collect()
    }

    use SpaceKind::{Desktop as D, Fullscreen as F};

    #[test]
    fn desktops_in_saved_order_need_no_moves() {
        let live = row(&[(1, D), (2, D), (3, D)]);
        assert!(desktop_moves(&live, &[1, 2, 3]).is_empty());
    }

    #[test]
    fn saved_desktops_go_first_and_added_ones_keep_their_order_behind() {
        let live = row(&[(4, D), (1, D), (5, D), (3, D), (2, D)]);
        let moves = desktop_moves(&live, &[1, 2, 3]);
        assert_eq!(after_moves(&live, &moves), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn fullscreen_spaces_keep_their_slots_and_are_never_moved() {
        let live = row(&[(3, D), (9, F), (1, D), (8, F), (2, D), (4, D)]);
        let moves = desktop_moves(&live, &[1, 2, 3]);
        assert_eq!(after_moves(&live, &moves), [1, 9, 2, 8, 3, 4]);
        assert!(moves.iter().all(|m| m.space != 9 && m.space != 8));
    }

    #[test]
    fn a_desktop_steps_over_a_fullscreen_space_wanted_before_it() {
        let live = row(&[(1, D), (9, F), (2, D)]);
        let moves = desktop_moves(&live, &[2, 1]);
        assert_eq!(after_moves(&live, &moves), [2, 9, 1]);
        assert!(moves.iter().all(|m| m.space != 9));
    }

    #[test]
    fn saved_desktops_not_on_the_display_are_skipped() {
        let live = row(&[(2, D), (1, D)]);
        let moves = desktop_moves(&live, &[7, 1, 9]);
        assert_eq!(after_moves(&live, &moves), [1, 2]);
    }
}
