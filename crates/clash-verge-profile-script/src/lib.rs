pub const ITEM_SCRIPT: &str = "// Define main function (script entry)

function main(config, profileName) {
  return config;
}
";

fn lowercase_key(key: &str) -> clash_verge_yaml::Value {
    let mut key = tristr::alias::String::from(key);
    key.make_ascii_lowercase();
    clash_verge_yaml::Value::from(key.as_str())
}

fn use_lowercase(config: clash_verge_yaml::Mapping) -> clash_verge_yaml::Mapping {
    let mut lowercased = clash_verge_yaml::Mapping::new();
    for (key, value) in config {
        if let Some(key_str) = key.as_str() {
            lowercased.insert(lowercase_key(key_str), value);
        }
    }
    lowercased
}

use anyhow::{Error, Result};
use clash_verge_logging::{Type, logging};
use clash_verge_yaml::{Mapping, Value};
use parking_lot::Mutex;
use rquickjs::{Context, Function, Runtime};
use serde::ser::SerializeMap as _;
use std::{
    cell::RefCell,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_OUTPUTS: usize = 1000;
const MAX_OUTPUT_SIZE: usize = 1024 * 1024; // 1MB
const MAX_JSON_SIZE: usize = 10 * 1024 * 1024; // 10MB
const MAX_INTERRUPT_CHECKS: u64 = 100_000;
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);
const RUNTIME_MEMORY_LIMIT: usize = 256 * 1024 * 1024;
const RUNTIME_STACK_SIZE: usize = 1024 * 1024;
const ERROR_FLAG: &str = "__error_flag__ ";

// Output limits are enforced here so an over-limit console call fails immediately instead of
// waiting for the next interpreter interrupt; the host side keeps the same caps as a backstop.
const CONSOLE_SCRIPT: &str = r#"var __verge_log_count = 0;
var __verge_log_size = 0;
function __verge_push_log(level, data) {
  var text = JSON.stringify(data, null, 2);
  // JSON.stringify returns undefined for undefined, functions and symbols; logging those must
  // not throw and abort the whole enhancement script.
  if (text === undefined) text = String(data);
  __verge_log_count = __verge_log_count + 1;
  __verge_log_size = __verge_log_size + level.length + text.length;
  if (__verge_log_count > 1000) throw new Error("Maximum number of log outputs exceeded");
  if (__verge_log_size > 1048576) throw new Error("Maximum output size exceeded");
  __verge_log__(level, text);
}
var console = Object.freeze({
  log(data){__verge_push_log("log",data)},
  info(data){__verge_push_log("info",data)},
  error(data){__verge_push_log("error",data)},
  debug(data){__verge_push_log("debug",data)},
  warn(data){__verge_push_log("warn",data)},
  table(data){__verge_push_log("table",data)},
});"#;

pub type ScriptResult = (
    Mapping,
    Vec<tristr::alias::String>,
    Vec<(tristr::alias::String, tristr::alias::String)>,
);
type EvalOutcome = (
    Result<Mapping, std::string::String>,
    Vec<(tristr::alias::String, tristr::alias::String)>,
);

// One runtime per worker thread: creating a QuickJS runtime per script is measurable and the
// runtime stays usable for later script runs on the same thread.
thread_local! {
    static JS_RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

fn with_runtime<T>(f: impl FnOnce(&Runtime) -> Result<T, std::string::String>) -> Result<T, std::string::String> {
    JS_RUNTIME.with(|slot| {
        if slot.borrow().is_none() {
            let runtime = Runtime::new().map_err(|err| format!("Failed to create the script runtime: {err}"))?;
            runtime.set_memory_limit(RUNTIME_MEMORY_LIMIT);
            runtime.set_max_stack_size(RUNTIME_STACK_SIZE);
            *slot.borrow_mut() = Some(runtime);
        }

        let slot = slot.borrow();
        let runtime = slot
            .as_ref()
            .ok_or_else(|| "script runtime is not initialized".to_owned())?;
        f(runtime)
    })
}

#[derive(Default)]
struct SandboxState {
    outputs: Vec<(tristr::alias::String, tristr::alias::String)>,
    total_size: usize,
    aborted: Option<&'static str>,
}

impl SandboxState {
    fn push_output(&mut self, level: tristr::alias::String, data: std::string::String) {
        if self.aborted.is_some() {
            return;
        }
        if self.outputs.len() >= MAX_OUTPUTS {
            self.aborted = Some("Maximum number of log outputs exceeded");
            return;
        }
        let new_size = self.total_size + level.len() + data.len();
        if new_size > MAX_OUTPUT_SIZE {
            self.aborted = Some("Maximum output size exceeded");
            return;
        }
        self.total_size = new_size;
        self.outputs.push((level, data.into()));
    }
}

/// Serializes the script input with lowercased top-level keys without cloning the values.
struct LowercaseKeys<'a>(&'a Mapping);

impl serde::Serialize for LowercaseKeys<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in self.0 {
            let Some(key) = key.as_str() else {
                continue;
            };
            map.serialize_entry(&key.to_ascii_lowercase(), value)?;
        }
        map.end()
    }
}

/// Never fails: exceptions are logged and the input config is returned unchanged.
pub async fn use_script(script: String, config: Mapping, name: &tristr::alias::String) -> ScriptResult {
    // The template is identity-plus-lowercasing; skip the engine round-trip.
    if script == ITEM_SCRIPT {
        return (use_lowercase(config), vec![], vec![]);
    }

    let json = match serde_json::to_string(&LowercaseKeys(&config)) {
        Ok(json) if json.len() <= MAX_JSON_SIZE => json,
        Ok(_) => {
            let message = "Configuration size exceeds maximum allowed size";
            return (config, vec![], vec![("exception".into(), message.into())]);
        }
        Err(err) => return (config, vec![], vec![("exception".into(), err.to_string().into())]),
    };

    let script_name = name.to_owned();
    let mut evaluated = tokio::task::spawn_blocking(move || eval_script(&script, &json, &script_name, SCRIPT_TIMEOUT));
    let (outcome, mut logs) = match tokio::time::timeout(SCRIPT_TIMEOUT, &mut evaluated).await {
        Ok(Ok(evaluated)) => evaluated,
        Ok(Err(join_err)) => (Err(format!("script task panicked: {join_err}")), vec![]),
        Err(_elapsed) => {
            // Aborting prevents queued work from starting; running blocking tasks cannot be stopped.
            evaluated.abort();
            (
                Err(format!("script execution timed out after {SCRIPT_TIMEOUT:?}")),
                vec![],
            )
        }
    };

    match outcome {
        Ok(result) => {
            // Compared against the config as handed in, not the lowercased copy the script saw.
            let changed_keys = result
                .iter()
                .filter(|(key, value)| {
                    key.as_str()
                        .is_none_or(|key| config.get(Value::from(key)) != Some(value))
                })
                .filter_map(|(key, _)| {
                    let mut key = key.as_str()?.to_owned();
                    key.make_ascii_lowercase();
                    Some(key.into())
                })
                .collect::<Vec<tristr::alias::String>>();
            (result, changed_keys, logs)
        }
        Err(reason) => {
            logs.push(("exception".into(), reason.as_str().into()));
            (config, vec![], logs)
        }
    }
}

/// Runs one script under the engine limits; console logs survive every failure path.
fn eval_script(script: &str, config_json: &str, name: &str, timeout: Duration) -> EvalOutcome {
    let state = Arc::new(Mutex::new(SandboxState::default()));
    let deadline = Instant::now() + timeout;
    let state_for_interrupt = Arc::clone(&state);

    let outcome = with_runtime(|runtime| -> Result<Mapping, std::string::String> {
        let mut checks = 0u64;
        runtime.set_interrupt_handler(Some(Box::new(move || {
            checks += 1;
            let mut state = state_for_interrupt.lock();
            if checks > MAX_INTERRUPT_CHECKS {
                state.aborted = Some("Maximum loop iterations exceeded");
                return true;
            }
            if Instant::now() >= deadline {
                state.aborted = Some("Script execution timed out");
                return true;
            }
            state.aborted.is_some()
        })));

        let outcome = eval_in_context(runtime, script, config_json, name, &state);
        runtime.set_interrupt_handler(None);
        outcome
    });

    let logs = state.lock().outputs.clone();
    (outcome, logs)
}

fn eval_in_context(
    runtime: &Runtime,
    script: &str,
    config_json: &str,
    name: &str,
    state: &Arc<Mutex<SandboxState>>,
) -> Result<Mapping, std::string::String> {
    let abort_reason = || state.lock().aborted.map(str::to_owned);

    let context = Context::full(runtime).map_err(|err| format!("Failed to create the script context: {err}"))?;
    context.with(|ctx| {
        let log_state = Arc::clone(state);
        let log = Function::new(
            ctx.clone(),
            move |level: std::string::String, data: std::string::String| {
                log_state.lock().push_output(level.into(), data);
            },
        )
        .map_err(|err| format!("Failed to register the script logger: {err}"))?;
        ctx.globals()
            .set("__verge_log__", log)
            .map_err(|err| format!("Failed to register the script logger: {err}"))?;
        ctx.eval::<(), _>(CONSOLE_SCRIPT)
            .map_err(|err| format!("Failed to prepare the script console: {err}"))?;

        // Bind the JSON as a global instead of embedding it in program source.
        ctx.globals()
            .set("__verge_config__", config_json)
            .map_err(|err| format!("Failed to bind config for script: {err}"))?;

        if name.chars().count() > 1024 {
            return Err("Name parameter too long".to_owned());
        }
        let safe_name = escape_js_string_for_single_quote(name);

        let error_flag_literal = format!("{:?}", ERROR_FLAG);
        let code = format!(
            r"try {{
{script};
JSON.stringify(main(JSON.parse(globalThis.__verge_config__),'{safe_name}')||'')
}} catch (err) {{
{error_flag_literal} + err.toString()
}}"
        );

        let result: Result<std::string::String, _> = ctx.eval(code.as_str());
        let result = match result {
            Ok(result) => result,
            Err(err) => {
                return Err(abort_reason().unwrap_or_else(|| format!("Script execution failed: {err}")));
            }
        };

        if let Some(reason) = result.strip_prefix(ERROR_FLAG) {
            return Err(reason.trim().to_owned());
        }
        if result.len() > MAX_JSON_SIZE {
            return Err("Script result exceeds maximum allowed size".to_owned());
        }

        match parse_json_safely(&result) {
            Ok(config) => Ok(use_lowercase(config)),
            Err(err) => {
                logging!(
                    error,
                    Type::Config,
                    "Script execution error: {err:#}. Script name: {name}"
                );
                Err("Script execution failed".to_owned())
            }
        }
    })
}

fn parse_json_safely(json_str: &str) -> Result<Mapping, Error> {
    if json_str.len() > MAX_JSON_SIZE {
        anyhow::bail!("JSON string too large");
    }

    let json_str = strip_outer_quotes(json_str);
    Ok(serde_json::from_str::<Mapping>(json_str)?)
}

// 安全地移除外层引号
fn strip_outer_quotes(s: &str) -> &str {
    let s = s.trim();
    if s.len() < 2 {
        return s;
    }

    let first = s.chars().next().unwrap_or_default();
    let last = s.chars().last().unwrap_or_default();
    let double_quote = char::from(34u8);
    let single_quote = char::from(39u8);

    if (first == double_quote && last == double_quote) || (first == single_quote && last == single_quote) {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

// 安全地转义字符串
fn escape_js_string_for_single_quote(s: &str) -> String {
    let source: std::string::String = s.chars().take(10240).collect();
    let backslash = char::from(92u8);
    let single_quote = char::from(39u8);
    let newline = char::from(10u8);
    let carriage_return = char::from(13u8);
    let mut escaped = std::string::String::with_capacity(source.len());

    for ch in source.chars() {
        if ch == backslash {
            escaped.push(backslash);
            escaped.push(backslash);
        } else if ch == single_quote {
            escaped.push(backslash);
            escaped.push(single_quote);
        } else if ch == newline {
            escaped.push(backslash);
            escaped.push(char::from(110u8));
        } else if ch == carriage_return {
            escaped.push(backslash);
            escaped.push(char::from(114u8));
        } else {
            escaped.push(ch);
        }
    }

    escaped
}

/// Syntax-checks a profile script with the same engine limits as execution.
pub fn validate(source: &str) -> Result<(), std::string::String> {
    use rquickjs::{Context, Runtime};
    use std::time::{Duration, Instant};

    const MEMORY_LIMIT: usize = 256 * 1024 * 1024;
    const STACK_SIZE: usize = 1024 * 1024;
    let runtime = Runtime::new().map_err(|err| err.to_string())?;
    runtime.set_memory_limit(MEMORY_LIMIT);
    runtime.set_max_stack_size(STACK_SIZE);

    let deadline = Instant::now() + Duration::from_secs(5);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));

    let result = (|| -> Result<(), std::string::String> {
        let context = Context::full(&runtime).map_err(|err| err.to_string())?;
        context.with(|ctx| {
            // Mirror execution globals so scripts that use them at the top level validate.
            ctx.eval::<(), _>(
                "var __verge_log__ = function(){}; var __verge_config__ = '{}';"
                    .as_bytes()
                    .to_vec(),
            )
            .map_err(|err| err.to_string())?;
            ctx.eval::<(), _>(CONSOLE_SCRIPT).map_err(|err| err.to_string())?;
            ctx.eval::<(), _>(source.as_bytes().to_vec())
                .map_err(|err| err.to_string())
        })
    })();

    runtime.set_interrupt_handler(None);
    result
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod tests {
    use super::use_lowercase;
    use super::{LowercaseKeys, MAX_OUTPUTS, eval_script, with_runtime};
    use clash_verge_yaml::Mapping;
    use std::time::{Duration, Instant};

    fn run(script: &str, config_json: &str) -> super::EvalOutcome {
        let name = "test-profile";
        eval_script(script, config_json, name, Duration::from_secs(1))
    }

    /// Runs a script against a JSON config and returns the transformed config as JSON.
    fn run_with_config(script: &str, config: serde_json::Value) -> serde_json::Value {
        let config_json = serde_json::to_string(&config).expect("config should serialize to JSON");
        let (outcome, _logs) = run(script, &config_json);
        let config = outcome.expect("script should succeed");
        serde_json::to_value(&config).expect("script output should serialize to JSON")
    }

    #[test]
    fn lowercased_script_input_matches_the_owned_mapping() -> anyhow::Result<()> {
        let config: Mapping = clash_verge_yaml::from_str(
            r"Mode: rule
mode: global
Rules:
  - one
nested:
  Key: 1
",
        )?;

        assert_eq!(
            serde_json::to_value(LowercaseKeys(&config))?,
            serde_json::to_value(use_lowercase(config))?
        );
        Ok(())
    }

    #[test]
    fn script_transforms_the_config_and_reports_logs() {
        let (outcome, logs) = run(
            r#"function main(config) {
                config.proxies = ["111"];
                console.log(config);
                return config;
            }"#,
            r#"{"rules":["111"],"tun":{"enable":false}}"#,
        );
        let config = outcome.expect("script should succeed");
        assert_eq!(
            config.get("proxies").and_then(|value| value.as_sequence()).cloned(),
            Some(vec![clash_verge_yaml::Value::from("111")])
        );
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0.as_str(), "log");
        assert!(logs[0].1.contains("rules"));
    }

    #[test]
    fn console_log_of_a_missing_value_still_transforms_the_config() {
        let (outcome, logs) = run(
            r#"function main(config) {
                console.log(config.missing);
                config.mode = "global";
                return config;
            }"#,
            r#"{"mode":"rule"}"#,
        );
        let config = outcome.expect("logging an undefined value must not fail the script");
        assert_eq!(config.get("mode").and_then(|value| value.as_str()), Some("global"));
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0.as_str(), "log");
        assert_eq!(logs[0].1.as_str(), "undefined");
    }

    #[test]
    fn runtime_exceptions_are_reported_to_the_caller() {
        let (outcome, _logs) = run(
            r#"function main() {
                throw new Error("boom");
            }"#,
            "{}",
        );
        let reason = outcome.expect_err("thrown exception should fail the script");
        assert!(reason.contains("Error: boom"), "{reason}");
    }

    #[test]
    fn validate_provides_the_execution_globals() {
        super::validate(
            r"const config = JSON.parse(globalThis.__verge_config__);
console.warn(config);
console.table(config);",
        )
        .expect("globals available during execution must also validate");
    }

    #[test]
    fn name_limit_counts_characters_not_escaped_bytes() {
        let name = "中".repeat(342);
        let (outcome, _logs) = eval_script(
            "function main(config, profileName) { return config; }",
            "{}",
            &name,
            Duration::from_secs(1),
        );
        outcome.expect("multi-byte profile names within the character limit must run");
    }

    #[test]
    fn output_limit_aborts_the_script() {
        let script = format!(
            r"function main(config) {{
                for (let i = 0; i < {MAX_OUTPUTS} + 5; i++) console.log({{ i }});
                return config;
            }}"
        );
        let (outcome, logs) = run(&script, "{}");
        let reason = outcome.expect_err("over-limit logging should fail the script");
        assert!(reason.contains("Maximum number of log outputs exceeded"), "{reason}");
        assert_eq!(logs.len(), MAX_OUTPUTS);
    }

    #[test]
    fn runaway_loop_is_interrupted_by_the_deadline() {
        let name = "test-profile";
        let started = std::time::Instant::now();
        let (outcome, _logs) = eval_script(
            r"function main() { while (true) {} }",
            "{}",
            name,
            Duration::from_millis(200),
        );
        let reason = outcome.expect_err("runaway loop should be interrupted");
        assert!(reason.contains("timed out"), "{reason}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn quickjs_supports_optional_chaining_and_nullish_coalescing() {
        let config = run_with_config(
            r#"function main(config) {
                config.proxies = config.proxies.map((proxy) => proxy?.name ?? proxy?.type ?? "unknown");
                config.missing = config.absent?.nested?.value ?? "fallback";
                config.first = config.proxies?.[0] ?? "none";
                return config;
            }"#,
            serde_json::json!({
                "proxies": [
                    { "name": "alpha", "type": "ss" },
                    { "type": "trojan" },
                ],
            }),
        );

        assert_eq!(
            config,
            serde_json::json!({
                "proxies": ["alpha", "trojan"],
                "missing": "fallback",
                "first": "alpha",
            })
        );
    }

    #[test]
    fn quickjs_supports_template_literals_destructuring_and_spread() {
        let config = run_with_config(
            r#"function main(config) {
                const { mode = "rule", proxies = [], ...rest } = config;
                const renamed = proxies.map(({ name, type, ...extra }) => ({
                    ...extra,
                    name: `${name}-${type}`,
                    tags: [...(extra.tags ?? []), "renamed"],
                }));
                return { ...rest, mode, proxies: renamed, count: renamed.length };
            }"#,
            serde_json::json!({
                "proxies": [
                    { "name": "alpha", "type": "ss", "port": 443 },
                    { "name": "beta", "type": "trojan", "tags": ["fast"] },
                ],
                "rules": ["DOMAIN-SUFFIX,example.com,PROXY"],
            }),
        );

        assert_eq!(
            config,
            serde_json::json!({
                "mode": "rule",
                "proxies": [
                    { "port": 443, "name": "alpha-ss", "tags": ["renamed"] },
                    { "name": "beta-trojan", "tags": ["fast", "renamed"] },
                ],
                "count": 2,
                "rules": ["DOMAIN-SUFFIX,example.com,PROXY"],
            })
        );
    }

    #[test]
    fn quickjs_supports_regexp_named_groups_and_lookbehind() {
        let config = run_with_config(
            r#"function main(config) {
                const match = config.label.match(/(?<region>hk|sg|us)-(?<id>\d{3})/);
                config.region = match?.groups?.region ?? "unknown";
                config.id = match?.groups?.id ?? "unknown";
                config.masked = config.endpoint.replace(/(?<=@)[a-z.]+/g, "example.org");
                config.local = config.endpoint.replace(/.*(?=@)/, "user");
                return config;
            }"#,
            serde_json::json!({
                "label": "node-sg-042",
                "endpoint": "alice@host.example.net",
            }),
        );

        assert_eq!(
            config,
            serde_json::json!({
                "label": "node-sg-042",
                "endpoint": "alice@host.example.net",
                "region": "sg",
                "id": "042",
                "masked": "alice@example.org",
                "local": "user@host.example.net",
            })
        );
    }

    #[test]
    fn quickjs_exposes_promise_map_set_and_json() {
        let config = run_with_config(
            r#"function main(config) {
                const resolved = Promise.resolve(1);
                config.promise_type = typeof Promise;
                config.promise_is_promise = resolved instanceof Promise;
                config.promise_tag = Object.prototype.toString.call(resolved);
                config.map_lookup = new Map([["alpha", 1], ["beta", 2]]).get("beta");
                config.set_values = Array.from(new Set([1, 2, 1, 3]));
                config.json_roundtrip = JSON.stringify(JSON.parse('{"a":[1,2],"b":"x"}'));
                return config;
            }"#,
            serde_json::json!({ "mode": "rule" }),
        );

        assert_eq!(
            config,
            serde_json::json!({
                "mode": "rule",
                "promise_type": "function",
                "promise_is_promise": true,
                "promise_tag": "[object Promise]",
                "map_lookup": 2,
                "set_values": [1, 2, 3],
                "json_roundtrip": "{\"a\":[1,2],\"b\":\"x\"}",
            })
        );
    }

    // Representative shape of subscription scripts users run, not a real user script; real
    // subscription scripts remain a manual release check.
    #[test]
    fn quickjs_runs_representative_large_subscription_script() {
        let mut proxies = Vec::new();
        for i in 0..200 {
            let region = ["hk", "sg", "us"][i % 3];
            proxies.push(serde_json::json!({
                "name": format!("{region}-{i:03}"),
                "type": if i % 2 == 0 { "ss" } else { "trojan" },
                "server": format!("node-{i:03}.example.com"),
                "port": 443,
                "udp": i % 2 == 0,
            }));
        }
        // Entries the script is expected to filter out.
        for i in 0..20 {
            proxies.push(serde_json::json!({
                "name": format!("info-{i:02}"),
                "type": "ss",
                "server": format!("info-{i:02}.example.com"),
                "port": 443,
            }));
        }
        let mut rules = Vec::new();
        for i in 0..2000 {
            rules.push(format!("DOMAIN-SUFFIX,site-{i:04}.example.com,PROXY"));
        }
        for i in 0..10 {
            rules.push(format!("GEOIP,CN{i},DIRECT"));
        }

        let script = r#"function main(config) {
            const prefixes = { hk: "HK", sg: "SG", us: "US" };
            const proxyName = /^(hk|sg|us)-(\d{3})$/;
            config.proxies = config.proxies
                .filter((proxy) => proxyName.test(proxy?.name ?? ""))
                .map((proxy) => {
                    const [, region, id] = proxy.name.match(proxyName);
                    return { ...proxy, name: `${prefixes[region]}-${id}` };
                });
            config.rules = config.rules
                .filter((rule) => rule.startsWith("DOMAIN-SUFFIX,"))
                .map((rule) => rule.replace(/,PROXY$/, ",Proxies"));
            config.rules.push("DOMAIN-SUFFIX,example.org,Proxies");
            config["proxy-groups"] = [{
                name: "Proxies",
                type: "select",
                proxies: config.proxies.map((proxy) => proxy.name),
            }];
            return config;
        }"#;

        let config_json = serde_json::to_string(&serde_json::json!({
            "mode": "rule",
            "proxies": proxies,
            "rules": rules,
            "tun": { "enable": false },
        }))
        .expect("large config should serialize to JSON");

        let started = Instant::now();
        let (outcome, logs) = run(script, &config_json);
        let elapsed = started.elapsed();

        let config = outcome.expect("large subscription script should succeed");
        let config = serde_json::to_value(&config).expect("script output should serialize to JSON");
        assert!(logs.is_empty());
        assert!(elapsed < Duration::from_secs(1), "large script took {elapsed:?}");
        assert_eq!(config["proxies"].as_array().map(Vec::len), Some(200));
        assert_eq!(config["rules"].as_array().map(Vec::len), Some(2001));
        assert_eq!(config["proxies"][0]["name"], "HK-000");
        assert_eq!(config["proxies"][199]["name"], "SG-199");
        assert_eq!(config["rules"][0], "DOMAIN-SUFFIX,site-0000.example.com,Proxies");
        assert_eq!(config["rules"][2000], "DOMAIN-SUFFIX,example.org,Proxies");
        assert_eq!(config["proxy-groups"][0]["proxies"].as_array().map(Vec::len), Some(200));
    }

    #[test]
    fn quickjs_thread_local_runtime_memory_stays_stable() {
        let script = r#"function main(config) {
            config.proxies = (config.proxies ?? []).map((proxy) => ({ ...proxy, name: `${proxy.name}-renamed` }));
            config.rules = (config.rules ?? []).map((rule) => rule.replace(/,PROXY$/, ",DIRECT"));
            return config;
        }"#;
        let config_json = r#"{"proxies":[{"name":"alpha","type":"ss"},{"name":"beta","type":"trojan"}],"rules":["DOMAIN-SUFFIX,alpha.example.com,PROXY"]}"#;
        let name = "test-profile";

        let measure = || {
            with_runtime(|runtime| {
                runtime.run_gc();
                Ok(runtime.memory_usage().memory_used_size)
            })
            .expect("script runtime should stay available")
        };

        // The thread-local runtime keeps bounded one-time state: interned atoms, compiled shapes and
        // shape-hash capacity. Warm it up so the assertion below observes only per-run growth.
        for _ in 0..100 {
            let (outcome, _logs) = eval_script(script, config_json, name, Duration::from_secs(1));
            outcome.expect("warm-up script should succeed");
        }
        let baseline = measure();

        for _ in 0..100 {
            let (outcome, _logs) = eval_script(script, config_json, name, Duration::from_secs(1));
            outcome.expect("repeated script should succeed");
        }

        let after = measure();
        assert!(
            after <= baseline,
            "thread-local runtime memory grew from {baseline} to {after} bytes across 100 repeated runs"
        );
    }
}
