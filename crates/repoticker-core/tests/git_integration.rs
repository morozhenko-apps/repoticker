use repoticker_core::{git, SyncDecision};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    base: PathBuf,
    seed: PathBuf,
    local: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn run(at: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(at)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git should be installed");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().into()
}

impl Fixture {
    fn new() -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "repoticker-git-{}-{}-{:?}",
            std::process::id(),
            timestamp,
            std::thread::current().id()
        ));
        fs::create_dir_all(&base).expect("fixture root");
        let seed = base.join("seed");
        let local = base.join("local");
        let remote = base.join("remote.git");
        fs::create_dir_all(&seed).expect("seed");
        run(
            &base,
            &[
                "init",
                "--bare",
                remote.to_str().expect("UTF-8 fixture path"),
            ],
        );
        run(&seed, &["init", "-b", "dev"]);
        run(&seed, &["config", "user.name", "RepoTicker tests"]);
        run(
            &seed,
            &["config", "user.email", "repoticker@example.invalid"],
        );
        fs::write(seed.join("tracked.txt"), "base\n").expect("initial fixture");
        run(&seed, &["add", "tracked.txt"]);
        run(&seed, &["commit", "-m", "base"]);
        run(
            &seed,
            &[
                "remote",
                "add",
                "origin",
                remote.to_str().expect("remote path"),
            ],
        );
        run(&seed, &["push", "--set-upstream", "origin", "dev"]);
        run(
            &base,
            &[
                "clone",
                "--branch",
                "dev",
                remote.to_str().expect("remote path"),
                local.to_str().expect("local path"),
            ],
        );
        run(&local, &["config", "user.name", "RepoTicker tests"]);
        run(
            &local,
            &["config", "user.email", "repoticker@example.invalid"],
        );
        Self { base, seed, local }
    }

    fn push_more(&self) {
        fs::write(self.seed.join("tracked.txt"), "remote updated\n").expect("update fixture");
        run(&self.seed, &["add", "tracked.txt"]);
        run(&self.seed, &["commit", "-m", "remote update"]);
        run(&self.seed, &["push", "origin", "dev"]);
    }
}

#[test]
fn discovery_is_shallow_ignores_snapshots_and_invalid_worktrees() {
    let f = Fixture::new();
    let hidden = f.base.join(".local").join("snapshots").join("copy");
    fs::create_dir_all(&hidden).expect("snapshot");
    let broken = f.base.join("broken");
    fs::create_dir_all(&broken).expect("broken");
    fs::write(broken.join(".git"), "gitdir: /nonexistent/worktree").expect("worktree");
    let found = git::discover(&f.base).expect("discover");
    assert_eq!(found, vec![f.local.clone(), f.seed.clone()]);
}

#[test]
fn fetch_only_changes_remote_refs_and_safe_pull_fast_forwards() {
    let f = Fixture::new();
    f.push_more();
    let before = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        git::fetch(&f.local).expect("fetch"),
        git::OperationOutcome::Fetched
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), before);
    let state = git::inspect(&f.local).expect("status");
    assert_eq!((state.ahead, state.behind), (0, 1));
    assert_eq!(state.decision, SyncDecision::FastForward { commits: 1 });
    assert_eq!(
        git::safe_pull(&f.local).expect("safe pull"),
        git::OperationOutcome::Updated(1)
    );
    assert_eq!(
        run(&f.local, &["rev-parse", "HEAD"]),
        run(&f.seed, &["rev-parse", "HEAD"])
    );
}

// Subprocess isolation avoids mutating the process-wide environment of parallel tests.
fn verify_checkout_environment(test_name: &str, variable: &str) {
    if let Some(checkout) = std::env::var_os("REPOTICKER_TEST_CHECKOUT") {
        let checkout = PathBuf::from(checkout);
        assert_eq!(
            git::inspect(&checkout).unwrap().decision,
            SyncDecision::UpToDate
        );
        assert_eq!(
            git::fetch(&checkout).unwrap(),
            git::OperationOutcome::Fetched
        );
        assert_eq!(
            git::inspect(&checkout).unwrap().decision,
            SyncDecision::FastForward { commits: 1 }
        );
        return;
    }

    let selected = Fixture::new();
    let other = Fixture::new();
    selected.push_more();
    fs::write(other.seed.join("tracked.txt"), "different remote history\n").unwrap();
    run(&other.seed, &["add", "tracked.txt"]);
    run(&other.seed, &["commit", "-m", "different remote update"]);
    run(&other.seed, &["push", "origin", "dev"]);
    // The alternate index deliberately differs from the selected working tree.
    fs::write(
        other.local.join("other-only.txt"),
        "synthetic staged change\n",
    )
    .unwrap();
    run(&other.local, &["add", "other-only.txt"]);
    let selected_head = run(&selected.local, &["rev-parse", "HEAD"]);
    let selected_tip = run(&selected.seed, &["rev-parse", "HEAD"]);
    let other_head = run(&other.local, &["rev-parse", "HEAD"]);
    let other_tracking = run(&other.local, &["rev-parse", "refs/remotes/origin/dev"]);
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", test_name, "--nocapture"])
        .env("REPOTICKER_TEST_CHECKOUT", &selected.local);
    match variable {
        "GIT_DIR" | "GIT_COMMON_DIR" => {
            child.env(variable, other.local.join(".git"));
        }
        "GIT_WORK_TREE" => {
            child.env(variable, &other.local);
        }
        "GIT_INDEX_FILE" => {
            child.env(variable, other.local.join(".git/index"));
        }
        "GIT_OBJECT_DIRECTORY" => {
            child.env(variable, other.local.join(".git/objects"));
        }
        "GIT_CONFIG_COUNT" => {
            child.env("GIT_CONFIG_COUNT", "invalid");
        }
        _ => panic!("unknown fixture override"),
    }
    let output = child.output().expect("isolated regression subprocess");
    assert!(
        output.status.success(),
        "{variable}: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(run(&selected.local, &["rev-parse", "HEAD"]), selected_head);
    assert_eq!(
        run(&selected.local, &["rev-parse", "refs/remotes/origin/dev"]),
        selected_tip
    );
    assert_eq!(
        git::inspect(&selected.local).unwrap().decision,
        SyncDecision::FastForward { commits: 1 }
    );
    assert_eq!(run(&other.local, &["rev-parse", "HEAD"]), other_head);
    assert_eq!(
        run(&other.local, &["rev-parse", "refs/remotes/origin/dev"]),
        other_tracking
    );
    assert_eq!(
        run(&other.local, &["status", "--porcelain"]),
        "A  other-only.txt"
    );
}

#[test]
fn inherited_git_dir_cannot_redirect_enrolled_checkout() {
    verify_checkout_environment(
        "inherited_git_dir_cannot_redirect_enrolled_checkout",
        "GIT_DIR",
    );
}

#[test]
fn inherited_common_dir_cannot_redirect_enrolled_checkout() {
    verify_checkout_environment(
        "inherited_common_dir_cannot_redirect_enrolled_checkout",
        "GIT_COMMON_DIR",
    );
}

#[test]
fn inherited_work_tree_cannot_redirect_enrolled_checkout() {
    verify_checkout_environment(
        "inherited_work_tree_cannot_redirect_enrolled_checkout",
        "GIT_WORK_TREE",
    );
}

#[test]
fn inherited_index_file_cannot_redirect_enrolled_checkout() {
    verify_checkout_environment(
        "inherited_index_file_cannot_redirect_enrolled_checkout",
        "GIT_INDEX_FILE",
    );
}

#[test]
fn inherited_object_directory_cannot_redirect_enrolled_checkout() {
    verify_checkout_environment(
        "inherited_object_directory_cannot_redirect_enrolled_checkout",
        "GIT_OBJECT_DIRECTORY",
    );
}

#[test]
fn inherited_config_count_cannot_redirect_enrolled_checkout() {
    verify_checkout_environment(
        "inherited_config_count_cannot_redirect_enrolled_checkout",
        "GIT_CONFIG_COUNT",
    );
}

#[test]
fn untracked_and_dirty_files_skip_without_stashing() {
    let f = Fixture::new();
    f.push_more();
    git::fetch(&f.local).expect("refresh remote refs");
    fs::write(f.local.join("untracked.txt"), "local content").expect("untracked");
    let before = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        git::safe_pull(&f.local).expect("decision"),
        git::OperationOutcome::Skipped(SyncDecision::LocalChanges)
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), before);
    assert_eq!(
        fs::read_to_string(f.local.join("untracked.txt")).expect("retained"),
        "local content"
    );
}

fn write_fixture_file(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn prepare_ignored_collision(f: &Fixture, incoming_path: &str) {
    // The local exclusion is not a tracked edit. Adding ignored paths to
    // normal status would incorrectly mark unrelated build output as dirty.
    fs::write(f.local.join(".git/info/exclude"), "/collision\n").unwrap();
    write_fixture_file(&f.seed, incoming_path, "upstream bytes");
    write_fixture_file(&f.seed, "tracked.txt", "incoming tracked update");
    run(&f.seed, &["add", "--", incoming_path, "tracked.txt"]);
    run(&f.seed, &["commit", "-m", "incoming collision"]);
    run(&f.seed, &["push", "origin", "dev"]);
    git::fetch(&f.local).unwrap();
    // An explicit command-line guard must beat the checkout's merge options.
    run(
        &f.local,
        &["config", "branch.dev.mergeOptions", "--overwrite-ignore"],
    );
}

fn assert_ignored_collision_refused(f: &Fixture, sync: bool) {
    let snapshot = git::inspect(&f.local).unwrap();
    assert!(!snapshot.dirty);
    assert_eq!(snapshot.decision, SyncDecision::FastForward { commits: 1 });
    let head = run(&f.local, &["rev-parse", "HEAD"]);
    let refs = run(&f.local, &["show-ref"]);
    let index = run(&f.local, &["ls-files", "--stage"]);
    let outcome = if sync {
        git::safe_sync(&f.local)
    } else {
        git::safe_pull(&f.local)
    };
    assert!(outcome.is_err(), "ignored collision must abort");
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), head);
    assert_eq!(run(&f.local, &["show-ref"]), refs);
    assert_eq!(run(&f.local, &["ls-files", "--stage"]), index);
    assert_eq!(run(&f.local, &["branch", "--show-current"]), "dev");
    assert_eq!(run(&f.local, &["status", "--porcelain"]), "");
    assert_eq!(
        fs::read_to_string(f.local.join("tracked.txt")).unwrap(),
        "base\n"
    );
}

#[test]
fn safe_pull_and_sync_refuse_ignored_file_directory_collisions() {
    // Exact ignored file; directory replaced by file; file replaced by
    // directory; existing ignored descendant overwritten by incoming tree.
    for (incoming, local) in [
        ("collision", "collision"),
        ("collision", "collision/local.txt"),
        ("collision/item.txt", "collision"),
        ("collision/item.txt", "collision/item.txt"),
    ] {
        for sync in [false, true] {
            let f = Fixture::new();
            prepare_ignored_collision(&f, incoming);
            write_fixture_file(&f.local, local, "local bytes");
            assert_ignored_collision_refused(&f, sync);
            let path = f.local.join(local);
            assert!(path.symlink_metadata().unwrap().file_type().is_file());
            assert_eq!(fs::read_to_string(&path).unwrap(), "local bytes");
            if local.starts_with("collision/") {
                assert!(f.local.join("collision").is_dir());
            } else {
                assert!(f.local.join("collision").is_file());
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn safe_pull_and_sync_preserve_ignored_symlink_and_target() {
    for sync in [false, true] {
        let f = Fixture::new();
        prepare_ignored_collision(&f, "collision");
        let target = f.base.join("symlink-target.txt");
        fs::write(&target, "outside checkout bytes").unwrap();
        let link = f.local.join("collision");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_ignored_collision_refused(&f, sync);
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), target);
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "outside checkout bytes"
        );
    }
}

#[test]
fn safe_pull_and_sync_keep_unrelated_ignored_files_and_fast_forward() {
    for sync in [false, true] {
        let f = Fixture::new();
        prepare_ignored_collision(&f, "elsewhere.txt");
        write_fixture_file(&f.local, "collision/cache.txt", "local bytes");
        let snapshot = git::inspect(&f.local).unwrap();
        assert!(!snapshot.dirty);
        assert_eq!(snapshot.decision, SyncDecision::FastForward { commits: 1 });
        let result = if sync {
            git::safe_sync(&f.local)
        } else {
            git::safe_pull(&f.local)
        };
        assert_eq!(result.unwrap(), git::OperationOutcome::Updated(1));
        assert_eq!(
            run(&f.local, &["rev-parse", "HEAD"]),
            run(&f.seed, &["rev-parse", "HEAD"])
        );
        assert_eq!(
            fs::read_to_string(f.local.join("collision/cache.txt")).unwrap(),
            "local bytes"
        );
        assert_eq!(
            fs::read_to_string(f.local.join("elsewhere.txt")).unwrap(),
            "upstream bytes"
        );
        assert_eq!(
            fs::read_to_string(f.local.join("tracked.txt")).unwrap(),
            "incoming tracked update"
        );
        assert_eq!(run(&f.local, &["status", "--porcelain"]), "");
    }
}

#[test]
fn divergent_commits_skip_without_merge() {
    let f = Fixture::new();
    fs::write(f.local.join("local.txt"), "local commit").expect("local");
    run(&f.local, &["add", "local.txt"]);
    run(&f.local, &["commit", "-m", "local commit"]);
    f.push_more();
    git::fetch(&f.local).expect("refresh remote refs");
    let before = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        git::safe_pull(&f.local).expect("decision"),
        git::OperationOutcome::Skipped(SyncDecision::Diverged)
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), before);
}

#[test]
fn branch_with_no_upstream_skips() {
    let f = Fixture::new();
    run(&f.local, &["branch", "--unset-upstream"]);
    assert_eq!(
        git::safe_pull(&f.local).expect("decision"),
        git::OperationOutcome::Skipped(SyncDecision::NoUpstream)
    );
}

#[test]
fn explicitly_enrolled_root_can_be_the_repository_itself() {
    let f = Fixture::new();
    assert_eq!(
        git::discover(&f.local).expect("explicit repo"),
        vec![f.local.clone()]
    );
}

#[test]
fn missing_root_and_relative_path_rejected() {
    assert!(git::discover(Path::new("/nonexistent/repoticker-root-test")).is_err());
    assert!(git::normalize_root("relative/path").is_err());
}

#[test]
fn safe_pull_uses_fetched_refs_without_implicit_network() {
    let f = Fixture::new();
    f.push_more();
    let old_remote_ref = run(&f.local, &["rev-parse", "refs/remotes/origin/dev"]);
    assert_eq!(
        git::safe_pull(&f.local).expect("no network pull"),
        git::OperationOutcome::AlreadyCurrent
    );
    assert_eq!(
        run(&f.local, &["rev-parse", "refs/remotes/origin/dev"]),
        old_remote_ref
    );
    git::fetch(&f.local).expect("explicit fetch");
    assert_eq!(
        git::safe_pull(&f.local).expect("fast forward"),
        git::OperationOutcome::Updated(1)
    );
}

#[test]
fn enrolled_checkout_resolution_accepts_only_canonical_discovered_repositories() {
    let f = Fixture::new();
    assert_eq!(
        git::resolve_enrolled_checkout(
            std::slice::from_ref(&f.base),
            f.local.to_str().expect("UTF-8 path"),
        )
        .expect("enrolled direct child"),
        f.local
    );
    // An unrelated checkout is not authorized just because it is valid.
    assert!(git::resolve_enrolled_checkout(
        std::slice::from_ref(&f.local),
        f.seed.to_str().expect("UTF-8 path")
    )
    .is_err());
    assert!(
        git::resolve_enrolled_checkout(std::slice::from_ref(&f.base), "relative/path").is_err()
    );
    assert!(git::resolve_enrolled_checkout(
        std::slice::from_ref(&f.base),
        f.base.join("not-found").to_str().expect("UTF-8 path")
    )
    .is_err());
}

#[test]
fn linked_worktree_requires_explicit_root_enrollment() {
    let f = Fixture::new();
    let worktree = f.base.join("linked-checkout");
    run(
        &f.local,
        &[
            "worktree",
            "add",
            "-b",
            "feature/linked",
            worktree.to_str().expect("UTF-8 worktree path"),
        ],
    );
    assert!(worktree.join(".git").is_file());
    let path = worktree.to_str().expect("UTF-8 worktree path");
    assert!(git::resolve_enrolled_checkout(std::slice::from_ref(&f.base), path).is_err());
    assert_eq!(
        git::resolve_enrolled_checkout(std::slice::from_ref(&worktree), path)
            .expect("explicitly enrolled linked worktree"),
        worktree
    );
}

#[test]
fn bounded_inspect_preserves_input_order_and_per_repository_errors() {
    let f = Fixture::new();
    let missing = f.base.join("removed-checkout");
    fs::write(f.local.join("untracked.txt"), "untracked").expect("dirty checkout");
    let paths = vec![f.seed.clone(), missing.clone(), f.local.clone()];
    let observed = git::inspect_all(paths.clone());
    assert_eq!(
        observed
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
        paths
    );
    let first = observed[0].1.as_ref().expect("first checkout status");
    assert!(!first.dirty);
    assert_eq!(first.path, f.seed);
    assert!(
        observed[1].1.is_err(),
        "missing checkout should be isolated"
    );
    let final_repo = observed[2].1.as_ref().expect("last checkout status");
    assert!(final_repo.dirty);
    assert_eq!(final_repo.path, f.local);
    assert_eq!(git::inspect_all(Vec::new()).len(), 0);
}

#[test]
fn operation_markers_still_block_safe_pull_after_single_admin_dir_resolution() {
    let f = Fixture::new();
    f.push_more();
    git::fetch(&f.local).expect("fetch updated ref");
    assert_eq!(
        git::inspect(&f.local).expect("before marker").decision,
        SyncDecision::FastForward { commits: 1 }
    );
    let rebase_dir = f.local.join(".git").join("rebase-merge");
    fs::create_dir(&rebase_dir).expect("fake in-progress marker");
    assert_eq!(
        git::inspect(&f.local).expect("in-progress state").decision,
        SyncDecision::GitOperationInProgress
    );
    assert_eq!(
        git::safe_pull(&f.local).expect("safe pull must fail closed"),
        git::OperationOutcome::Skipped(SyncDecision::GitOperationInProgress)
    );
    fs::remove_dir(rebase_dir).expect("clear marker");
    assert_eq!(
        git::inspect(&f.local).expect("after marker").decision,
        SyncDecision::FastForward { commits: 1 }
    );
}

fn bisect_commits(repo: &Path) {
    for index in 1..=2 {
        fs::write(
            repo.join("tracked.txt"),
            format!("bisect fixture {index}\n"),
        )
        .unwrap();
        run(repo, &["add", "tracked.txt"]);
        run(repo, &["commit", "-m", "bisect fixture"]);
    }
}

#[test]
fn no_checkout_bisect_blocks_ahead_sync_until_reset() {
    let f = Fixture::new();
    bisect_commits(&f.local);
    let bare = f.base.join("remote.git");
    let remote_before = run(&bare, &["rev-parse", "refs/heads/dev"]);
    let head = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::LocalAhead
    );

    run(
        &f.local,
        &["bisect", "start", "--no-checkout", "HEAD", "HEAD~2"],
    );
    assert_eq!(run(&f.local, &["symbolic-ref", "--short", "HEAD"]), "dev");
    assert!(run(&f.local, &["status", "--porcelain"]).is_empty());
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::GitOperationInProgress
    );
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::GitOperationInProgress)
    );
    assert_eq!(run(&bare, &["rev-parse", "refs/heads/dev"]), remote_before);
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), head);
    run(&f.local, &["bisect", "reset"]);
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::LocalAhead
    );
}

#[test]
fn no_checkout_bisect_blocks_behind_sync_until_reset() {
    let f = Fixture::new();
    bisect_commits(&f.seed);
    run(&f.seed, &["push", "origin", "dev"]);
    git::fetch(&f.local).unwrap();
    git::safe_pull(&f.local).unwrap();
    let head = run(&f.local, &["rev-parse", "HEAD"]);
    f.push_more();
    git::fetch(&f.local).unwrap();
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::FastForward { commits: 1 }
    );

    run(
        &f.local,
        &["bisect", "start", "--no-checkout", "HEAD", "HEAD~2"],
    );
    assert_eq!(run(&f.local, &["symbolic-ref", "--short", "HEAD"]), "dev");
    assert!(run(&f.local, &["status", "--porcelain"]).is_empty());
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::GitOperationInProgress
    );
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::GitOperationInProgress)
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), head);
    run(&f.local, &["bisect", "reset"]);
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::FastForward { commits: 1 }
    );
}

#[test]
fn no_checkout_bisect_is_scoped_to_linked_worktree() {
    let f = Fixture::new();
    let linked = f.base.join("linked-bisect-worktree");
    run(
        &f.local,
        &[
            "worktree",
            "add",
            "-b",
            "feature/bisect",
            linked.to_str().unwrap(),
        ],
    );
    run(
        &linked,
        &["push", "--set-upstream", "origin", "feature/bisect"],
    );
    bisect_commits(&linked);
    assert_eq!(
        git::inspect(&linked).unwrap().decision,
        SyncDecision::LocalAhead
    );

    run(
        &linked,
        &["bisect", "start", "--no-checkout", "HEAD", "HEAD~2"],
    );
    assert_eq!(
        run(&linked, &["symbolic-ref", "--short", "HEAD"]),
        "feature/bisect"
    );
    assert_eq!(
        git::inspect(&linked).unwrap().decision,
        SyncDecision::GitOperationInProgress
    );
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::UpToDate
    );
    assert_eq!(
        git::safe_sync(&linked).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::GitOperationInProgress)
    );
    run(&linked, &["bisect", "reset"]);
    assert_eq!(
        git::inspect(&linked).unwrap().decision,
        SyncDecision::LocalAhead
    );
}

#[test]
fn all_git_operation_markers_resolve_under_absolute_git_dir_in_linked_worktree() {
    let f = Fixture::new();
    let linked = f.base.join("linked-marker-worktree");
    run(
        &f.local,
        &[
            "worktree",
            "add",
            "-b",
            "feature/markers",
            linked.to_str().expect("UTF-8 checkout path"),
        ],
    );
    for repo in [&f.local, &linked] {
        let absolute_git_dir = PathBuf::from(run(repo, &["rev-parse", "--absolute-git-dir"]));
        assert!(absolute_git_dir.is_absolute());
        assert!(absolute_git_dir.exists());
        for marker in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
            "BISECT_START",
            "BISECT_LOG",
            "BISECT_HEAD",
        ] {
            let expected = PathBuf::from(run(repo, &["rev-parse", "--git-path", marker]));
            let expected = if expected.is_absolute() {
                expected
            } else {
                repo.join(expected)
            };
            assert_eq!(absolute_git_dir.join(marker), expected);
        }
        let marker_dir = absolute_git_dir.join("rebase-merge");
        fs::create_dir(&marker_dir).expect("marker directory");
        assert!(git::inspect(repo).is_ok());
        fs::remove_dir(marker_dir).expect("remove marker");
    }
}

#[cfg(unix)]
#[test]
fn uncertain_git_operation_marker_blocks_safe_sync_without_following_symlinks() {
    use std::os::unix::fs::symlink;

    for target in ["missing-marker-target", "BISECT_LOG"] {
        let f = Fixture::new();
        f.push_more();
        git::fetch(&f.local).expect("fetch");
        let before = run(&f.local, &["rev-parse", "HEAD"]);
        let admin = PathBuf::from(run(&f.local, &["rev-parse", "--absolute-git-dir"]));
        let marker = admin.join("BISECT_LOG");
        symlink(target, &marker).expect("uncertain marker");
        assert_eq!(
            git::inspect(&f.local).expect("inspection").decision,
            SyncDecision::GitOperationInProgress
        );
        assert_eq!(
            git::safe_sync(&f.local).expect("safe sync"),
            git::OperationOutcome::Skipped(SyncDecision::GitOperationInProgress)
        );
        assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), before);
        assert!(fs::symlink_metadata(&marker).is_ok());
        fs::remove_file(marker).expect("remove marker");
        assert_eq!(
            git::inspect(&f.local).expect("inspection").decision,
            SyncDecision::FastForward { commits: 1 }
        );
    }
}

#[test]
fn custom_ignored_child_folders_affect_only_implicit_shallow_discovery() {
    let f = Fixture::new();
    let ignored = vec!["local".to_owned()];
    assert_eq!(
        git::discover_with_ignored(&f.base, &ignored).expect("filtered discovery"),
        vec![f.seed.clone()]
    );
    // Explicitly enrolled child checkouts retain their original authority.
    assert_eq!(
        git::discover_with_ignored(&f.local, &ignored).expect("explicit root"),
        vec![f.local.clone()]
    );
    let (discovered, failures) =
        git::discover_all_with_ignored(&[f.base.clone(), f.local.clone()], &ignored);
    assert!(failures.is_empty());
    assert_eq!(discovered, vec![f.local.clone(), f.seed.clone()]);
    let path = f.local.to_str().expect("UTF-8 test checkout");
    assert!(
        git::resolve_enrolled_checkout_with_ignored(std::slice::from_ref(&f.base), path, &ignored)
            .is_err(),
        "ignored implicit checkout cannot bypass filtering through navigation IPC"
    );
    assert_eq!(
        git::resolve_enrolled_checkout_with_ignored(std::slice::from_ref(&f.local), path, &ignored)
            .expect("explicit root still valid"),
        f.local
    );
    // Old APIs and older persisted config without ignores remain unchanged.
    assert_eq!(
        git::discover(&f.base).expect("legacy discovery"),
        vec![f.local.clone(), f.seed.clone()]
    );
}

#[test]
fn ignore_names_are_exact_validated_bounded_and_unicode_capable() {
    assert_eq!(
        git::validate_ignored_child_names(vec![
            " Réservé ".into(),
            "Archive".into(),
            "Archive".into()
        ])
        .unwrap(),
        vec!["Archive".to_owned(), "Réservé".to_owned()]
    );
    for invalid in [
        "",
        " ",
        ".",
        "..",
        "a/b",
        "a\\b",
        "line\nbreak",
        "nul\0here",
    ] {
        assert!(
            git::validate_ignored_child_names(vec![invalid.into()]).is_err(),
            "invalid child name: {invalid:?}"
        );
    }
    assert!(git::validate_ignored_child_names(vec!["é".repeat(128)]).is_err());
    assert!(
        git::validate_ignored_child_names((0..101).map(|i| format!("repo{i}")).collect()).is_err()
    );
    assert_eq!(
        git::validate_ignored_child_names(vec![]).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn built_in_exclusions_remain_enforced_without_custom_configuration() {
    let f = Fixture::new();
    let generated = f.base.join("target");
    run(
        &f.base,
        &[
            "clone",
            f.local.to_str().expect("fixture source"),
            generated.to_str().expect("fixture destination"),
        ],
    );
    assert!(!git::discover(&f.base).unwrap().contains(&generated));
    assert!(!git::discover_with_ignored(&f.base, &[])
        .unwrap()
        .contains(&generated));
    // Built-in ignored children remain separate from explicit root choices.
    assert_eq!(git::discover(&generated).unwrap(), vec![generated]);
}

#[test]
fn safe_sync_pushes_strictly_ahead_clean_branch_without_force_or_worktree_changes() {
    let f = Fixture::new();
    let old_remote = run(&f.seed, &["rev-parse", "refs/remotes/origin/dev"]);
    fs::write(f.local.join("tracked.txt"), "local change\n").expect("edit local");
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "safe ahead"]);
    let head = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::LocalAhead
    );
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Pushed(1)
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        run(&f.seed, &["rev-parse", "refs/remotes/origin/dev"]),
        old_remote
    );
    let bare = f.base.join("remote.git");
    assert_eq!(run(&bare, &["rev-parse", "refs/heads/dev"]), head);
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::AlreadyCurrent,
        "successful push updates the local tracking tip for this standard upstream"
    );
    assert_eq!(run(&bare, &["rev-parse", "refs/heads/dev"]), head);
    git::fetch(&f.local).unwrap();
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::AlreadyCurrent
    );
}

#[test]
fn safe_sync_keeps_offline_fast_forward_for_clean_behind_branch() {
    let f = Fixture::new();
    f.push_more();
    git::fetch(&f.local).expect("explicit fetch");
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Updated(1)
    );
    assert_eq!(
        run(&f.local, &["rev-parse", "HEAD"]),
        run(&f.seed, &["rev-parse", "HEAD"])
    );
}

#[test]
fn safe_sync_fails_closed_when_remote_advanced_beyond_stale_tracking_ref() {
    let f = Fixture::new();
    fs::write(f.local.join("tracked.txt"), "local ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "local ahead"]);
    let local_head = run(&f.local, &["rev-parse", "HEAD"]);
    f.push_more();
    let remote_head = run(&f.seed, &["rev-parse", "HEAD"]);
    assert!(
        git::safe_push(&f.local).is_err(),
        "remote must reject non-fast-forward"
    );
    assert_eq!(
        run(&f.base.join("remote.git"), &["rev-parse", "refs/heads/dev"]),
        remote_head
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), local_head);
}

#[test]
fn safe_sync_skips_dirty_and_diverged_and_no_upstream() {
    let f = Fixture::new();
    fs::write(f.local.join("untracked.txt"), "local").unwrap();
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::LocalChanges)
    );
    fs::remove_file(f.local.join("untracked.txt")).unwrap();
    run(&f.local, &["branch", "--unset-upstream"]);
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::NoUpstream)
    );
    run(&f.local, &["branch", "--set-upstream-to=origin/dev"]);
    fs::write(f.local.join("tracked.txt"), "local ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "local"]);
    f.push_more();
    git::fetch(&f.local).unwrap();
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::Diverged)
    );
}

#[test]
fn safe_push_rejects_split_push_url_or_nonmatching_upstream_branch() {
    let f = Fixture::new();
    fs::write(f.local.join("tracked.txt"), "ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "ahead"]);
    run(
        &f.local,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            f.seed.to_str().expect("path"),
        ],
    );
    assert!(
        git::safe_push(&f.local).is_err(),
        "split push URL must be refused"
    );
    run(
        &f.local,
        &["config", "--unset-all", "remote.origin.pushurl"],
    );
    // Keep the alternate upstream valid and strictly behind local HEAD.
    // This must exercise a mismatched push branch, not NoUpstream.
    let tip = run(&f.local, &["rev-parse", "refs/remotes/origin/dev"]);
    run(&f.local, &["update-ref", "refs/remotes/origin/other", &tip]);
    run(
        &f.local,
        &["config", "branch.dev.merge", "refs/heads/other"],
    );
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::LocalAhead
    );
    assert!(
        git::safe_push(&f.local).is_err(),
        "unmatched merge ref must be refused"
    );
}

#[cfg(unix)]
#[test]
fn safe_push_respects_failing_pre_push_hook_without_bypassing_hooks() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    fs::write(f.local.join("tracked.txt"), "ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "ahead"]);
    let hook = f.local.join(".git").join("hooks").join("pre-push");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let previous = run(&f.base.join("remote.git"), &["rev-parse", "refs/heads/dev"]);
    assert!(git::safe_push(&f.local).is_err());
    assert_eq!(
        run(&f.base.join("remote.git"), &["rev-parse", "refs/heads/dev"]),
        previous
    );
}

#[test]
fn safe_push_refuses_to_recreate_deleted_upstream_branch() {
    let f = Fixture::new();
    fs::write(f.local.join("tracked.txt"), "local ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "local ahead"]);
    let original_head = run(&f.local, &["rev-parse", "HEAD"]);
    let bare = f.base.join("remote.git");
    run(&bare, &["update-ref", "-d", "refs/heads/dev"]);
    assert_eq!(
        git::inspect(&f.local).unwrap().decision,
        SyncDecision::LocalAhead
    );

    let error = git::safe_sync(&f.local).unwrap_err();
    assert!(error.to_string().contains("ls-remote"));
    let exists = Command::new("git")
        .arg("-C")
        .arg(&bare)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/dev"])
        .status()
        .expect("git should be installed")
        .success();
    assert!(!exists, "Safe push must not recreate a deleted upstream");
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), original_head);
}

#[test]
fn safe_push_refuses_remotely_advanced_tip_before_a_network_write() {
    let f = Fixture::new();
    f.push_more();
    git::fetch(&f.local).expect("prepare current upstream");
    assert_eq!(
        git::safe_pull(&f.local).expect("start from fetched upstream"),
        git::OperationOutcome::Updated(1)
    );
    fs::write(f.local.join("tracked.txt"), "local ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "ahead from fetched upstream"]);
    let local_head = run(&f.local, &["rev-parse", "HEAD"]);
    fs::write(f.seed.join("tracked.txt"), "remote moved again\n").unwrap();
    run(&f.seed, &["add", "tracked.txt"]);
    run(&f.seed, &["commit", "-m", "remote moved after fetch"]);
    run(&f.seed, &["push", "origin", "dev"]);
    let remote_head = run(&f.seed, &["rev-parse", "HEAD"]);
    let error = git::safe_push(&f.local).unwrap_err();
    assert!(error
        .to_string()
        .contains("Remote upstream moved since Fetch"));
    assert_eq!(
        run(&f.base.join("remote.git"), &["rev-parse", "refs/heads/dev"]),
        remote_head,
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), local_head);
}

fn tracked_submodule_fixture() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let module_source = f.base.join("module-source");
    fs::create_dir_all(&module_source).expect("submodule source");
    run(&module_source, &["init", "-b", "dev"]);
    run(&module_source, &["config", "user.name", "RepoTicker tests"]);
    run(
        &module_source,
        &["config", "user.email", "repoticker@example.invalid"],
    );
    fs::write(module_source.join("library.txt"), "initial\n").expect("module file");
    run(&module_source, &["add", "library.txt"]);
    run(&module_source, &["commit", "-m", "submodule base"]);

    run(
        &f.local,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            module_source.to_str().expect("UTF-8 fixture"),
            "vendor/lib",
        ],
    );
    run(&f.local, &["commit", "-m", "track submodule"]);
    assert_eq!(
        git::safe_sync(&f.local).expect("publish initial submodule"),
        git::OperationOutcome::Pushed(1)
    );
    // The other fixture checkout must share the same parent before
    // creating further remote commits during later test transitions.
    run(&f.seed, &["fetch", "origin"]);
    run(&f.seed, &["merge", "--ff-only", "origin/dev"]);
    let tracked = f.local.join("vendor/lib");
    (f, tracked)
}

#[test]
fn configured_ignore_all_cannot_hide_dirty_submodule_from_safe_push() {
    let (f, module) = tracked_submodule_fixture();
    fs::write(module.join("nested-untracked.txt"), "must remain").unwrap();
    run(&f.local, &["config", "diff.ignoreSubmodules", "all"]);
    fs::write(f.local.join("tracked.txt"), "ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(
        &f.local,
        &["commit", "-m", "ahead while submodule is dirty"],
    );
    let before_head = run(&f.local, &["rev-parse", "HEAD"]);
    let remote = f.base.join("remote.git");
    let before_remote = run(&remote, &["rev-parse", "refs/heads/dev"]);
    assert_eq!(
        run(
            &f.local,
            &["status", "--porcelain=v1", "--untracked-files=normal"]
        ),
        "",
        "fixture must reproduce the user-configured hidden nested changes"
    );
    let status = git::inspect(&f.local).expect("strict submodule-aware status");
    assert!(status.dirty);
    assert_eq!(status.decision, SyncDecision::LocalChanges);
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::LocalChanges)
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(
        run(&remote, &["rev-parse", "refs/heads/dev"]),
        before_remote
    );
    assert_eq!(
        fs::read_to_string(module.join("nested-untracked.txt")).unwrap(),
        "must remain"
    );
}

#[test]
fn configured_ignore_all_cannot_hide_dirty_submodule_from_safe_pull() {
    let (f, module) = tracked_submodule_fixture();
    f.push_more();
    git::fetch(&f.local).expect("fetched remote");
    run(&f.local, &["config", "submodule.vendor/lib.ignore", "all"]);
    fs::write(module.join("nested-untracked.txt"), "preserve").unwrap();
    let before_head = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        run(
            &f.local,
            &["status", "--porcelain=v1", "--untracked-files=normal"]
        ),
        ""
    );
    let status = git::inspect(&f.local).unwrap();
    assert!(status.dirty);
    assert_eq!(status.behind, 1);
    assert_eq!(status.decision, SyncDecision::LocalChanges);
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Skipped(SyncDecision::LocalChanges)
    );
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(
        fs::read_to_string(module.join("nested-untracked.txt")).unwrap(),
        "preserve"
    );
}

#[test]
fn safe_sync_uses_configured_origin_when_second_remote_is_present() {
    let f = Fixture::new();
    let origin = f.base.join("remote.git");
    let mirror = f.base.join("other-remote.git");
    run(
        &f.base,
        &[
            "clone",
            "--bare",
            origin.to_str().expect("origin"),
            mirror.to_str().expect("mirror"),
        ],
    );
    run(
        &f.local,
        &["remote", "add", "mirror", mirror.to_str().expect("mirror")],
    );
    let mirror_tip = run(&mirror, &["rev-parse", "refs/heads/dev"]);
    fs::write(f.local.join("tracked.txt"), "outbound\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "outbound via origin"]);
    let local_head = run(&f.local, &["rev-parse", "HEAD"]);
    assert_eq!(
        git::safe_sync(&f.local).unwrap(),
        git::OperationOutcome::Pushed(1)
    );
    assert_eq!(run(&origin, &["rev-parse", "refs/heads/dev"]), local_head);
    assert_eq!(
        run(&mirror, &["rev-parse", "refs/heads/dev"]),
        mirror_tip,
        "a second configured remote must not be an implicit push destination"
    );
}

#[cfg(unix)]
#[test]
fn custom_hookspath_pre_push_failure_blocks_safe_sync_without_mutation() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let hooks_dir = f.base.join("custom-hooks");
    fs::create_dir(&hooks_dir).expect("hooks folder");
    let evidence = f.base.join("hook-executed");
    let hook = hooks_dir.join("pre-push");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\nprintf invoked > '{}'\nexit 1\n",
            evidence.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    run(
        &f.local,
        &[
            "config",
            "core.hooksPath",
            hooks_dir.to_str().expect("hooks path"),
        ],
    );
    fs::write(f.local.join("tracked.txt"), "local ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "ahead with custom hooks dir"]);
    let remote = f.base.join("remote.git");
    let before = run(&remote, &["rev-parse", "refs/heads/dev"]);
    let local = run(&f.local, &["rev-parse", "HEAD"]);
    assert!(git::safe_sync(&f.local).is_err());
    assert!(evidence.is_file(), "custom hook must actually run");
    assert_eq!(fs::read_to_string(evidence).unwrap(), "invoked");
    assert_eq!(run(&remote, &["rev-parse", "refs/heads/dev"]), before);
    assert_eq!(run(&f.local, &["rev-parse", "HEAD"]), local);
}

#[test]
fn safe_push_uses_explicit_upstream_despite_custom_default_push_settings() {
    let f = Fixture::new();
    let origin = f.base.join("remote.git");
    let mirror = f.base.join("mirror.git");
    run(
        &f.base,
        &[
            "clone",
            "--bare",
            origin.to_str().expect("origin path"),
            mirror.to_str().expect("mirror path"),
        ],
    );
    run(
        &f.local,
        &["remote", "add", "mirror", mirror.to_str().expect("mirror")],
    );
    run(&f.local, &["config", "remote.pushDefault", "mirror"]);
    run(&f.local, &["config", "branch.dev.pushRemote", "mirror"]);
    run(&f.local, &["config", "push.default", "matching"]);
    run(&f.local, &["config", "push.followTags", "true"]);
    run(
        &f.local,
        &[
            "config",
            "remote.origin.push",
            "refs/heads/dev:refs/heads/unwanted",
        ],
    );

    let original = run(&origin, &["rev-parse", "refs/heads/dev"]);
    let mirror_before = run(&mirror, &["rev-parse", "refs/heads/dev"]);
    fs::write(f.local.join("tracked.txt"), "ahead for explicit push\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "only configured upstream"]);
    run(
        &f.local,
        &["tag", "-a", "unwanted-tag", "-m", "should not follow"],
    );
    let committed = run(&f.local, &["rev-parse", "HEAD"]);
    assert_ne!(committed, original);

    assert_eq!(
        git::safe_sync(&f.local).expect("explicit pinned push"),
        git::OperationOutcome::Pushed(1)
    );
    assert_eq!(run(&origin, &["rev-parse", "refs/heads/dev"]), committed);
    assert_eq!(
        run(&mirror, &["rev-parse", "refs/heads/dev"]),
        mirror_before,
        "pushRemote must not redirect pinned Safe sync"
    );
    for suffix in ["refs/heads/unwanted", "refs/tags/unwanted-tag"] {
        let exists = Command::new("git")
            .arg("-C")
            .arg(&origin)
            .args(["show-ref", "--verify", "--quiet", suffix])
            .status()
            .expect("git installed")
            .success();
        assert!(!exists, "explicit refspec may not push {suffix}");
    }
}

#[test]
fn mirror_mode_cannot_turn_safe_sync_into_an_all_refs_push() {
    let f = Fixture::new();
    fs::write(f.local.join("tracked.txt"), "local ahead\n").unwrap();
    run(&f.local, &["add", "tracked.txt"]);
    run(&f.local, &["commit", "-m", "ahead with mirror configured"]);
    let remote = f.base.join("remote.git");
    let before = run(&remote, &["rev-parse", "refs/heads/dev"]);
    run(&f.local, &["config", "remote.origin.mirror", "true"]);
    let outcome = git::safe_sync(&f.local);
    assert!(
        outcome.is_err(),
        "mirror cannot silently change exact-ref push"
    );
    assert_eq!(
        run(&remote, &["rev-parse", "refs/heads/dev"]),
        before,
        "incompatible mirror option must not update the server"
    );
}
