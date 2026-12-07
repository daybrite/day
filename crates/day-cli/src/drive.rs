// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! `day drive`: execute dayscript steps against an already-running app (docs/agent.md).
//!
//! The session registry (sessions.rs) holds the engine coordinates a previous `day launch`
//! recorded; this command connects, runs the given steps, and reports one JSON object per step
//! on stdout (an array). Steps use the walkthrough vocabulary in either spelling:
//!
//! ```json
//! [{"navigate": {"route": "controls"}}, {"wait_idle": null}, {"screenshot": "controls"}]
//! [{"op": "tap", "id": "increment"}]
//! ```
//!
//! Screenshots are written under `build/day/screenshots/_drive/` and reported as `{path,
//! pngBase64}` so callers (the MCP server, agents) can show the pixels without re-reading disk.

use std::io::{BufRead, BufReader, Write};

use day_script_protocol::{Reply, Request, ScriptStep};

use crate::cli::{CliError, ErrKind};
use crate::meta::Project;
use crate::script;
use crate::sessions;
use crate::targets::Target;

/// The Ok value is the run's verdict code: 0, or the script-failure code when steps failed;
/// the per-step JSON report on stdout already carries the detail.
pub fn run(project: &Project, target: &Target, steps_json: &str) -> Result<i32, CliError> {
    let steps: Vec<serde_json::Value> = serde_json::from_str(steps_json)
        .map_err(|e| CliError::usage(format!("--steps-json must be a JSON array of steps: {e}")))?;
    // Validate every operation before connecting or driving the first one.
    let steps = steps
        .into_iter()
        .map(ScriptStep::from_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| CliError::usage(e.to_string()))?;
    let Some(session) = sessions::find(&project.root, target.name) else {
        return Err(CliError::env(format!(
            "no live session for {} — `day launch -t {}` first (sessions: build/day/sessions.json)",
            target.name, target.name
        )));
    };

    if let Some(udid) = session.ios_simulator {
        crate::ops::remember_ios_simulator(udid);
    }
    script::forward_engine(target.kind, session.engine_port);
    let stream = script::connect(
        session.engine_port,
        script::connect_window_secs(target.kind),
    )
    .map_err(|e| {
        sessions::remove(&project.root, target.name);
        CliError::env(format!(
            "cannot reach the {} engine on port {}: {e} (is the app still running?)",
            target.name, session.engine_port
        ))
    })?;
    let mut stream = stream;
    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|e| CliError::failure(e.to_string()))?,
    );

    let shot_dir = crate::ops::staged_root(project).join("screenshots/_drive");
    let _ = std::fs::create_dir_all(&shot_dir);

    let mut results: Vec<serde_json::Value> = Vec::new();
    let mut failed = 0usize;
    for parsed in steps {
        let step = parsed.to_value();
        let op = step
            .get("op")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        // `pause` sleeps runner-side (the engine must not block the UI thread).
        if op == "pause" {
            let secs = step
                .get("secs")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.5);
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
            results.push(serde_json::json!({"op": "pause", "ok": true}));
            continue;
        }
        // Like `launch --script`, allow the engine's UI dispatch and implicit retries to
        // finish before declaring the connection lost (including explicit long waits).
        let budget = parsed.step.wait_budget_secs();
        stream
            .set_read_timeout(Some(script::read_window(
                script::connect_window_secs(target.kind),
                budget,
            )))
            .map_err(|e| CliError::failure(e.to_string()))?;
        let req = Request {
            token: session.engine_token.clone(),
            step: parsed.step,
        };
        let mut line = serde_json::to_string(&req).unwrap();
        line.push('\n');
        let reply: Reply = match stream
            .write_all(line.as_bytes())
            .map_err(|e| e.to_string())
            .and_then(|()| {
                let mut reply = String::new();
                let n = reader.read_line(&mut reply).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("EOF".into());
                }
                serde_json::from_str(reply.trim()).map_err(|e| e.to_string())
            }) {
            Ok(r) => r,
            Err(e) => {
                results.push(serde_json::json!({"op": op, "ok": false, "error": format!("engine connection lost: {e}")}));
                failed += 1;
                break;
            }
        };
        let ok = reply.ok;
        if !ok {
            failed += 1;
        }
        let mut result = serde_json::json!({
            "op": op,
            "ok": ok,
        });
        if let Some(err) = reply.error.as_deref() {
            result["error"] = serde_json::Value::String(err.into());
        }
        if let Some(id) = step.get("id") {
            result["id"] = id.clone();
        }
        if op == "screenshot" && ok {
            let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("shot");
            // Same precedence as a scripted run (script.rs): the device capture is the real
            // picture on a device or simulator, the in-process one on desktop. Splitting the rule
            // between the two entry points would frame the same screen two different ways.
            let in_process = reply
                .png_base64
                .as_deref()
                .filter(|_| target.kind == crate::targets::TargetKind::Desktop);
            if let Some(b64) = in_process {
                let path = shot_dir.join(format!("{name}.png"));
                let bytes = script::b64decode_public(b64);
                let _ = std::fs::write(&path, bytes);
                result["screenshot"] = serde_json::json!({
                    "path": path.display().to_string(),
                    "pngBase64": b64,
                });
            } else {
                // Device-side capture, inlined for parity with the in-process path. When it
                // refuses, an in-process capture the backend did supply stands in.
                let path = shot_dir.join(format!("{name}.png"));
                let fallback = reply.png_base64.as_deref();
                if script::device_screenshot(
                    target,
                    &path,
                    reply.capture_revision.is_some(),
                    Some(session.started_at),
                )
                .is_ok()
                {
                    let b64 = std::fs::read(&path).map_or_default(|b| script::b64encode_public(&b));
                    result["screenshot"] = serde_json::json!({
                        "path": path.display().to_string(),
                        "pngBase64": b64,
                    });
                } else if let Some(b64) = fallback {
                    let bytes = script::b64decode_public(b64);
                    let _ = std::fs::write(&path, bytes);
                    result["screenshot"] = serde_json::json!({
                        "path": path.display().to_string(),
                        "pngBase64": b64,
                        "framing": "content",
                    });
                } else {
                    result["ok"] = serde_json::Value::Bool(false);
                    result["error"] = serde_json::Value::String(
                        "screenshot unsupported and device capture failed".into(),
                    );
                    failed += 1;
                }
            }
        }
        results.push(result);
    }

    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "target": target.name,
            "steps": results,
            "failed": failed,
        }))
        .unwrap()
    );
    Ok(if failed > 0 {
        ErrKind::Script.exit_code()
    } else {
        0
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn invalid_steps_are_usage_errors_before_session_lookup_or_execution() {
        let project = crate::meta::Project {
            root: std::env::temp_dir().join("day-drive-invalid-fixture"),
            manifest: toml::from_str("schema = 1\n[app]\nid = 'test.fixture'").unwrap(),
        };
        for fixture in [
            r#"[{"wait_idle":null},{"tap":{}}]"#,
            r#"[{"tap":{"id":"fixture","op":"wait_idle"}}]"#,
            r#"[{"pause":-1}]"#,
            r#"[{"resize":"other"}]"#,
        ] {
            let error = super::run(
                &project,
                crate::targets::find("macos-appkit").unwrap(),
                fixture,
            )
            .unwrap_err();
            assert_eq!(error.exit_code(), crate::cli::ErrKind::Usage.exit_code());
        }
    }
}
