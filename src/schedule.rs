//! 并发调度：谁能开始、下一个该谁上。
//!
//! 规则（`docs/spec.md` §7.3）：
//! - 互斥粒度是单个工程：同一工程同时只跑一个任务。Gradle 共用一个 `build\`
//!   目录、Flutter 抢 `.dart_tool`、.NET 抢 `obj\bin`、Cargo 抢 `target\`，
//!   并行只会互相踩。
//! - 不同工程可以并行，上限由调用方给（默认 2）。
//! - 需要设备的任务（install / 真机 run）走同一条车道：adb 只有一个，并发安装会抢设备、
//!   `flutter run` 的日志也会混成一团。`flutter run -d windows` 这类本机目标不进这条车道。
//!
//! 这里只有判断，不碰进程也不碰界面，所以能单测。

use crate::model::TaskAction;

/// 一个等着上车的任务：工程 id + 动作。
///
/// `device` 由调用方按「工程 + 动作 + 运行目标」算好：动作本身可能用设备，
/// 但目标是桌面或浏览器时其实不用 adb。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub project: String,
    pub action: TaskAction,
    /// 自定义命令的稳定 id；预设动作总是 None。
    pub custom_id: Option<u64>,
    pub device: bool,
}

impl Candidate {
    /// 只按动作判断的保守构造：`GradleInstall*` 恒真，`FlutterRun` 当成可能用设备。
    pub fn new(project: impl Into<String>, action: TaskAction) -> Self {
        Candidate {
            project: project.into(),
            action,
            custom_id: None,
            device: action.needs_device(),
        }
    }

    pub fn custom(project: impl Into<String>, id: u64) -> Self {
        Candidate {
            project: project.into(),
            action: TaskAction::Custom,
            custom_id: Some(id),
            device: false,
        }
    }

    /// 用工程的真实判定覆盖「要不要设备」，`app.rs` 派发时走这条。
    pub fn needs_device(mut self, device: bool) -> Self {
        self.device = device;
        self
    }
}

/// 这个候选现在能不能起：容量够、工程不忙、设备没被别人占。
pub fn ready(active: &[Candidate], candidate: &Candidate, limit: usize) -> bool {
    if limit == 0 || active.len() >= limit {
        return false;
    }
    if active.iter().any(|job| job.project == candidate.project) {
        return false;
    }
    if candidate.device && active.iter().any(|job| job.device) {
        return false;
    }
    true
}

/// 收不收这个候选：同工程同动作已在跑或在排队，就当重复点击，直接忽略。
pub fn accepts(active: &[Candidate], queued: &[Candidate], candidate: &Candidate) -> bool {
    !active.iter().chain(queued.iter()).any(|other| {
        other.project == candidate.project
            && other.action == candidate.action
            && other.custom_id == candidate.custom_id
    })
}

/// 从队列里挑下一个能跑的，返回它在队列里的下标。
///
/// 从前住后扫，跳过被车道或容量挡住的——队头那个要设备、而设备正忙时，
/// 不该把后面能跑的普通构建一起堵住。
pub fn pick(active: &[Candidate], queue: &[Candidate], limit: usize) -> Option<usize> {
    if limit == 0 || active.len() >= limit {
        return None;
    }
    queue
        .iter()
        .position(|candidate| ready(active, candidate, limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(project: &str, action: TaskAction) -> Candidate {
        Candidate::new(project, action)
    }

    #[test]
    fn limit_caps_how_many_run_at_once() {
        let active = vec![
            job("a", TaskAction::CargoBuildDebug),
            job("b", TaskAction::CargoBuildDebug),
        ];
        assert!(!ready(&active, &job("c", TaskAction::CargoBuildDebug), 2));
        assert!(ready(&active, &job("c", TaskAction::CargoBuildDebug), 3));
        assert!(
            !ready(&[], &job("a", TaskAction::CargoBuildDebug), 0),
            "0 就是不许跑"
        );
    }

    #[test]
    fn one_project_runs_one_task_at_a_time() {
        let active = vec![job("a", TaskAction::GradleClean)];
        // 同工程的另一个动作也得等：clean 和 build 抢同一个 build 目录
        assert!(!ready(&active, &job("a", TaskAction::GradleDebug), 4));
        assert!(ready(&active, &job("b", TaskAction::GradleDebug), 4));
    }

    #[test]
    fn device_tasks_share_a_single_lane() {
        let active = vec![job("a", TaskAction::GradleInstallDebug)];
        assert!(
            !ready(&active, &job("b", TaskAction::GradleInstallDebug), 4),
            "两个 install 不能同时抢一个 adb"
        );
        assert!(
            !ready(&active, &job("b", TaskAction::FlutterRun), 4),
            "run 和 install 也抢设备"
        );
        assert!(
            ready(&active, &job("b", TaskAction::GradleDebug), 4),
            "纯编译不碰设备，可以并行"
        );
    }

    #[test]
    fn a_desktop_run_does_not_take_the_device_lane() {
        // -d windows / -d chrome 是本机进程：设备车道被 install 占着也能跑
        let active = vec![job("a", TaskAction::GradleInstallDebug)];
        let desktop_run = Candidate::new("b", TaskAction::FlutterRun).needs_device(false);
        assert!(ready(&active, &desktop_run, 4));

        let phone_run = Candidate::new("b", TaskAction::FlutterRun).needs_device(true);
        assert!(!ready(&active, &phone_run, 4), "真机 run 还是要让位给 adb");

        // 两台机器上的桌面 run 互不影响，但同一工程仍然只跑一个
        let active = vec![Candidate::new("a", TaskAction::FlutterRun).needs_device(false)];
        assert!(ready(
            &active,
            &Candidate::new("b", TaskAction::FlutterRun).needs_device(false),
            4
        ));
        assert!(!ready(
            &active,
            &Candidate::new("a", TaskAction::FlutterClean),
            4
        ));
    }

    #[test]
    fn duplicates_are_rejected_against_running_and_queued() {
        let active = vec![job("a", TaskAction::GradleDebug)];
        let queued = vec![job("b", TaskAction::CargoBuildDebug)];
        assert!(!accepts(
            &active,
            &queued,
            &job("a", TaskAction::GradleDebug)
        ));
        assert!(!accepts(
            &active,
            &queued,
            &job("b", TaskAction::CargoBuildDebug)
        ));
        // 同工程换个动作不算重复：clean 之后接着 build 是正常用法
        assert!(accepts(
            &active,
            &queued,
            &job("a", TaskAction::GradleClean)
        ));
        assert!(accepts(
            &active,
            &queued,
            &job("c", TaskAction::GradleDebug)
        ));
    }

    #[test]
    fn custom_actions_are_deduplicated_by_command_id() {
        let first = Candidate::custom("a", 1);
        let second = Candidate::custom("a", 2);
        assert!(!accepts(&[], &[first.clone()], &first));
        assert!(accepts(&[], &[first], &second));
    }

    #[test]
    fn pick_takes_the_queue_head() {
        let queue = vec![
            job("a", TaskAction::GradleDebug),
            job("b", TaskAction::CargoBuildDebug),
        ];
        assert_eq!(pick(&[], &queue, 2), Some(0));
    }

    #[test]
    fn pick_skips_a_blocked_head_without_reordering_the_rest() {
        // 队头要设备但设备正忙，后面两个工程本身也忙：只能挑到 d
        let active = vec![
            job("a", TaskAction::GradleInstallDebug),
            job("b", TaskAction::GradleDebug),
        ];
        let queue = vec![
            job("x", TaskAction::GradleInstallRelease),
            job("b", TaskAction::GradleDebug),
            job("d", TaskAction::CargoBuildDebug),
        ];
        assert_eq!(pick(&active, &queue, 3), Some(2));
    }

    #[test]
    fn pick_returns_nothing_when_the_deck_is_full() {
        let active = vec![
            job("a", TaskAction::GradleDebug),
            job("b", TaskAction::CargoBuildDebug),
        ];
        let queue = vec![job("c", TaskAction::GradleDebug)];
        assert_eq!(pick(&active, &queue, 2), None);
        assert_eq!(pick(&active, &queue, 1), None);
    }
}
