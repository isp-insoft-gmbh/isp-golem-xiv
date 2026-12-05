#!/usr/bin/env nu
use std/assert
use deploy.nu [deployment-metadata multipart-body]

def main [] {
  let version = "0123456789abcdef0123456789abcdef01234567"
  let metadata = deployment-metadata $version "dummy-private-key" "dummy-webhook-secret" "dummy-client-secret"
  assert equal $metadata.main_module "index.js"
  assert equal ($metadata.bindings | where name == VERSION | get 0.text) $version
  assert equal ($metadata.bindings | where type == secret_text | get name) [APP_PRIVATE_KEY WEBHOOK_SECRET APP_CLIENT_SECRET]
  assert equal ($metadata.bindings | where name == APP_CLIENT_SECRET | get 0.text) "dummy-client-secret"
  assert equal ($metadata.bindings | where name == COORDINATOR | get 0) {name: COORDINATOR, type: durable_object_namespace, class_name: Coordinator}
  assert equal ($metadata.bindings | where name == SESSION_CACHE | get 0) {name: SESSION_CACHE, type: d1, database_id: "84eefdd7-fcf5-4945-afe7-c5403d5d958e"}
  assert equal ($metadata.bindings | where name == CREDENTIAL_PROFILES | get 0) {name: CREDENTIAL_PROFILES, type: durable_object_namespace, class_name: CredentialProfiles}
  assert (not ("CREDENTIAL_PROFILE_PUBLIC_KEY" in ($metadata.bindings | get name)))
  assert equal $metadata.migrations {new_tag: "credential-profiles-sqlite-v1", steps: [{new_sqlite_classes: [Coordinator]} {new_sqlite_classes: [CredentialProfiles]}]}
  # Custom failure logs persist; invocation logs, which would record request URLs, stay off.
  assert equal $metadata.observability {enabled: true, logs: {enabled: true, invocation_logs: false, persist: true}, redact_query_string: true}
  let public = 0x[0900000000000000000000000000000000000000000000000000000000000000] | encode base64
  let upgrade = deployment-metadata $version key secret client "coordinator-sqlite-v1" $public
  assert equal $upgrade.migrations {old_tag: "coordinator-sqlite-v1", new_tag: "credential-profiles-sqlite-v1", steps: [{new_sqlite_classes: [CredentialProfiles]}]}
  let redeployment = deployment-metadata $version key secret client "credential-profiles-sqlite-v1" $public
  assert (not ("migrations" in $redeployment))
  assert equal ($redeployment.bindings | where name == CREDENTIAL_PROFILE_PUBLIC_KEY | get 0) {name: CREDENTIAL_PROFILE_PUBLIC_KEY, type: plain_text, text: $public}
  let ops_pin = "fedcba9876543210fedcba9876543210fedcba98"
  let execution = deployment-metadata $version key secret client "credential-profiles-sqlite-v1" $public $ops_pin "mapped-fixture"
  assert equal ($execution.bindings | where name == CREDENTIAL_WORKFLOW_SHA | get 0) {name: CREDENTIAL_WORKFLOW_SHA, type: plain_text, text: $ops_pin}
  assert equal ($execution.bindings | where name == CREDENTIAL_SEAT_LOGIN | get 0.text) "mapped-fixture"
  assert (not ("CREDENTIAL_WORKFLOW_SHA" in ($redeployment.bindings | get name)))
  assert error { deployment-metadata $version key secret client "credential-profiles-sqlite-v1" "" $ops_pin "mapped-fixture" }
  assert error { deployment-metadata $version key secret client "credential-profiles-sqlite-v1" $public "bad-pin" "mapped-fixture" }
  assert error { deployment-metadata $version key secret client "credential-profiles-sqlite-v1" $public $ops_pin }
  assert error { deployment-metadata $version key secret client "credential-profiles-sqlite-v1" $public $ops_pin "invalid--seat" }
  let disabled = deployment-metadata $version key secret client "credential-profiles-sqlite-v1"
  assert (not ("migrations" in $disabled))
  assert equal ($disabled.bindings | where name == CREDENTIAL_PROFILES | length) 1
  assert (not ("CREDENTIAL_PROFILE_PUBLIC_KEY" in ($disabled.bindings | get name)))
  for invalid in ["wrong-key" ($public | str replace --regex '.$' 'A') $"($public)\n" ('A' | fill --width 43 | append '=' | str join)] {
    assert error { deployment-metadata $version key secret client "credential-profiles-sqlite-v1" $invalid }
  }
  assert error { deployment-metadata $version key secret client unknown }
  assert error { deployment-metadata "bad-version" key secret client }
  assert error { deployment-metadata $version "" secret client }
  assert error { deployment-metadata $version key "" client }
  assert error { deployment-metadata $version key secret "" }
  let boundary = "golem-test-boundary-123456"
  let javascript = 'import wasm from "./index_bg.wasm"; export default {};' | into binary
  # Includes invalid UTF-8, NUL and newline bytes: text conversion would corrupt it.
  let wasm = 0x[0061736d01000000fffe000d0a]
  let coordinator = 'import { appJwt } from "./runtime.js"; export class Coordinator {}' | into binary
  let runtime = 'export function appJwt() {}' | into binary
  let body = multipart-body $metadata $javascript $wasm $coordinator $runtime $boundary
  let delimiter = $"--($boundary)" | into binary
  let parts = $body | bytes split $delimiter
  assert equal ($parts | length) 7
  assert equal ($parts | get 0) 0x[]
  assert equal ($parts | get 6) ("--\r\n" | into binary)
  let metadata_part = $parts | get 1 | bytes split ("\r\n\r\n" | into binary)
  let decoded = $metadata_part | get 1 | decode utf-8 | str trim | from json
  assert equal $decoded $metadata
  let javascript_part = $parts | get 2 | bytes split ("\r\n\r\n" | into binary)
  assert (($javascript_part | get 0 | decode utf-8) | str contains "Content-Type: application/javascript+module")
  assert equal ($javascript_part | get 1) ([$javascript ("\r\n" | into binary)] | bytes collect)
  let wasm_part = $parts | get 3 | bytes split ("\r\n\r\n" | into binary)
  assert (($wasm_part | get 0 | decode utf-8) | str contains 'filename="index_bg.wasm"')
  assert (($wasm_part | get 0 | decode utf-8) | str contains "Content-Type: application/wasm")
  assert equal ($wasm_part | skip 1 | bytes collect ("\r\n\r\n" | into binary)) ([$wasm ("\r\n" | into binary)] | bytes collect)
  for module in [{index: 4, name: coordinator.js, data: $coordinator} {index: 5, name: runtime.js, data: $runtime}] {
    let part = $parts | get $module.index | bytes split ("\r\n\r\n" | into binary)
    assert (($part | get 0 | decode utf-8) | str contains $'filename="($module.name)"')
    assert (($part | get 0 | decode utf-8) | str contains 'Content-Type: application/javascript+module')
    assert equal ($part | get 1) ([$module.data ("\r\n" | into binary)] | bytes collect)
  }
  assert error { multipart-body $metadata $javascript $wasm $coordinator $runtime "bad\r\nboundary" }
  for index in 0..3 {
    let modules = [$javascript $wasm $coordinator $runtime] | update $index ($boundary | into binary)
    assert error { multipart-body $metadata $modules.0 $modules.1 $modules.2 $modules.3 $boundary }
  }
  assert error { multipart-body $metadata 0x[] $wasm $coordinator $runtime $boundary }
  assert error { multipart-body $metadata $javascript 0x[0061736d] $coordinator $runtime $boundary }
  let colliding_wasm = [$wasm ($boundary | into binary)] | bytes collect
  assert error { multipart-body $metadata $javascript $colliding_wasm $coordinator $runtime $boundary }
  assert error { multipart-body $metadata $javascript $wasm 0x[] $runtime $boundary }
  assert error { multipart-body $metadata $javascript $wasm $coordinator 0x[] $boundary }
  assert error { multipart-body $metadata (("x" | fill --width 5_000_001) | into binary) $wasm $coordinator $runtime $boundary }
  # The real entrypoint must refuse local execution before reading any secrets.
  let refused = with-env {GITHUB_ACTIONS: "false"} {
    ^nu --no-config-file ($env.FILE_PWD | path join deploy.nu) | complete
  }
  assert ($refused.exit_code != 0)
  assert ($refused.stderr | str contains "Deployment is restricted")
  print "deploy: metadata, multipart binary integrity, boundary checks, CI restriction passed"
}
