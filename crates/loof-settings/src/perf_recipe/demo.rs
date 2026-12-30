//! A made-up run of the performance recipe: about the figures of the first run on the test laptop,
//! with the Host's wake-ups pushed over their budget at rest, under the real budgets of
//! the recipe. It serves the unit tests of the engine
//! and of the result card, and the capture of the Developer section without a core
//! (`LOOF_SETTINGS_GPUI_SHELL_DEMO=advanced-perf-result`): nothing in it was measured.

use loof_settings_model::perf_recipe::{
    ContextInfo, DisplayInfo, GloofInfo, Journal, Load, MachineInfo, PhaseRecord, ProcessFootprint,
    RECIPE_VERSION, Role, SurfaceInfo, ThreadFootprint, phase_by_id, verdicts,
};

/// The machine of the demonstration: a laptop on battery with two screens.
pub fn machine() -> MachineInfo {
    MachineInfo {
        windows_build: "26100.4652".to_owned(),
        cpu: "Demo CPU @ 3.0 GHz".to_owned(),
        logical_cpus: 16,
        power: "battery".to_owned(),
        ram_total_mb: Some(32_768),
        ram_available_mb: Some(18_432),
        displays: vec![
            DisplayInfo {
                width: 2560,
                height: 1440,
                scale_percent: 150,
                primary: true,
            },
            DisplayInfo {
                width: 1920,
                height: 1080,
                scale_percent: 100,
                primary: false,
            },
        ],
    }
}

fn thread(tid: u32, name: &str, wakeups: f64, cpu: f64) -> ThreadFootprint {
    ThreadFootprint {
        tid,
        name: Some(name.to_owned()),
        cpu_ms_per_s: cpu,
        wakeups_per_s: wakeups,
    }
}

#[allow(clippy::too_many_arguments)]
fn process(
    role: Role,
    cpu: f64,
    wakeups: f64,
    working_set: f64,
    private: f64,
    gdi: u32,
    user: u32,
    threads: Vec<ThreadFootprint>,
) -> ProcessFootprint {
    ProcessFootprint {
        role,
        pid: 1_000 + role as u32,
        restarted: false,
        cpu_ms_per_s: cpu,
        wakeups_per_s: wakeups,
        working_set_mb: working_set,
        private_mb: private,
        // Made up: half of what is private and resident.
        private_ws_mb: (private.min(working_set) * 0.5).round(),
        gdi,
        user,
        threads,
    }
}

/// The shell of the demonstration: a Bar with a clock and a processor gauge, a Dock.
fn context() -> ContextInfo {
    ContextInfo {
        theme: "Daylight".to_owned(),
        surfaces: vec![
            SurfaceInfo {
                name: "top".to_owned(),
                kind: "bar".to_owned(),
                modules: vec!["start".to_owned(), "datetime".to_owned(), "cpu".to_owned()],
                gloofy: None,
            },
            SurfaceInfo {
                name: "main".to_owned(),
                kind: "dock".to_owned(),
                modules: vec!["applications".to_owned(), "systray".to_owned()],
                gloofy: None,
            },
        ],
    }
}

fn record(id: &str, processes: Vec<ProcessFootprint>, ready_ms: Option<u64>) -> PhaseRecord {
    let phase = phase_by_id(id).expect("a phase of the recipe");
    PhaseRecord {
        id: id.to_owned(),
        duration_ms: phase.duration.as_millis() as u64,
        perturbed: false,
        cancelled: false,
        skipped: false,
        ready_ms,
        verdicts: verdicts(phase, &Load::of(&context()), &processes, ready_ms),
        processes,
    }
}

/// A complete run of `version` started at `started_utc`. `host_cpu` and `host_wakeups` are the
/// Host's figures at rest; the Core's follow them, so that two runs of different figures give
/// deltas everywhere. With the figures of the demonstration (3.1 ms/s and 72/s) the Host's
/// wake-ups are over budget at rest, twice.
pub fn journal(version: &str, started_utc: &str, host_cpu: f64, host_wakeups: f64) -> Journal {
    let core_cpu = (host_cpu * 2.2 * 10.).round() / 10.;
    let core_wakeups = (host_wakeups * 1.6).round();
    let rest_far = vec![
        process(
            Role::Core,
            core_cpu,
            core_wakeups,
            63.,
            25.,
            45,
            33,
            vec![
                thread(11, "loof-systray", 22., 2.1),
                thread(12, "loof-taskbar-hider", 18., 2.6),
                thread(13, "loof-window-watch", 14., 0.5),
            ],
        ),
        process(
            Role::Host,
            host_cpu,
            host_wakeups,
            51.,
            133.,
            50,
            30,
            vec![
                thread(21, "cursor-tracking", 20., 0.5),
                thread(22, "main", 12., 1.6),
                thread(23, "clock", 4., 0.1),
            ],
        ),
    ];
    let after_restart = vec![
        process(Role::Core, 7.3, 116., 68., 22., 43, 42, vec![]),
        process(Role::Host, 1.4, 70., 81., 128., 50, 33, vec![]),
    ];
    Journal {
        recipe: RECIPE_VERSION,
        started_utc: started_utc.to_owned(),
        gloof: GloofInfo {
            version: version.to_owned(),
            channel: "beta".to_owned(),
            installation: "public".to_owned(),
            commit: Some("ffd28729".to_owned()),
        },
        machine: machine(),
        context: context(),
        phases: vec![
            record("rest-far", rest_far, None),
            record(
                "rest-near",
                vec![
                    process(Role::Core, 6.2, 117., 63., 25., 45, 33, vec![]),
                    process(Role::Host, 0.4, 13., 51., 133., 50, 30, vec![]),
                ],
                None,
            ),
            record(
                "fullscreen",
                vec![
                    process(Role::Core, 4.7, 115., 63., 25., 45, 33, vec![]),
                    process(Role::Host, 3.9, 10., 51., 133., 50, 30, vec![]),
                ],
                None,
            ),
            record("restart", vec![], Some(1_120)),
            record("rest-after-restart", after_restart, None),
            record(
                "settings-memory",
                vec![process(Role::Settings, 6.2, 20., 87., 90., 52, 24, vec![])],
                None,
            ),
        ],
    }
}

/// The run of the demonstration and the one before it, for the capture.
pub fn pair() -> (Journal, Journal) {
    (
        journal("0.1.0-beta.3", "2026-10-28T14:32:05Z", 3.1, 72.),
        journal("0.1.0-beta.2", "2026-10-26T09:14:40Z", 3.6, 81.),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::perf_recipe::PHASES_V1;

    #[test]
    fn the_demonstration_has_every_phase_and_two_budgets_over() {
        let (current, previous) = pair();
        let ids: Vec<&str> = current.phases.iter().map(|p| p.id.as_str()).collect();
        let expected: Vec<&str> = PHASES_V1.iter().map(|p| p.id).collect();
        assert_eq!(ids, expected);
        let over = |journal: &Journal| {
            journal
                .phases
                .iter()
                .flat_map(|phase| &phase.verdicts)
                .filter(|verdict| !verdict.ok)
                .count()
        };
        assert_eq!(over(&current), 2);
        // The earlier run was worse: more of its budgets were over.
        assert!(over(&previous) >= over(&current));
        // Both read back after the trip through JSON the journals make.
        let text = serde_json::to_string(&current).unwrap();
        assert_eq!(serde_json::from_str::<Journal>(&text).unwrap(), current);
    }
}
