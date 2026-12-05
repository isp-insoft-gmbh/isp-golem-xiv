#!/usr/bin/env nu
# Deliberately uses the Workers API: cf deploy consumes a different build format.
# Upload is atomic with secrets, so first deployment has no unbound-secret window.
const SESSION_DATABASE_ID = "84eefdd7-fcf5-4945-afe7-c5403d5d958e"
export def deployment-metadata [version: string, private_key: string, webhook_secret: string, client_secret: string, migration_tag: string = "", profile_public_key: string = "", credential_workflow_sha: string = "", credential_seat_login: string = ""] {
  if $version !~ '^[a-f0-9]{40}$' { error make {msg: "VERSION must be a commit SHA"} }
  if ($private_key | is-empty) or ($webhook_secret | is-empty) or ($client_secret | is-empty) {
    error make {msg: "Worker secrets must not be empty"}
  }
  let profile_binding = if ($profile_public_key | is-empty) { [] } else {
    # Standard padded Base64 of 32 raw X25519 public-key bytes, not a PEM or a private key.
    if $profile_public_key !~ '^[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$' or $profile_public_key =~ '^A{43}=$' {
      error make {msg: "Invalid CREDENTIAL_PROFILE_PUBLIC_KEY"}
    }
    [{name: CREDENTIAL_PROFILE_PUBLIC_KEY, type: plain_text, text: $profile_public_key}]
  }
  let execution_binding = if ($credential_workflow_sha | is-empty) { [] } else {
    let valid_seat = $credential_seat_login =~ '^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$' and not ($credential_seat_login | str contains '--')
    if $credential_workflow_sha !~ '^[a-f0-9]{40}$' or ($profile_binding | is-empty) or not $valid_seat {
      error make {msg: "Credential execution needs an exact ops commit SHA, profile public key and mapped seat login"}
    }
    [
      {name: CREDENTIAL_WORKFLOW_SHA, type: plain_text, text: $credential_workflow_sha}
      {name: CREDENTIAL_SEAT_LOGIN, type: plain_text, text: $credential_seat_login}
    ]
  }
  let profile_migration = {new_sqlite_classes: [CredentialProfiles]}
  let migrations = match $migration_tag {
    "" => { {migrations: {new_tag: "credential-profiles-sqlite-v1", steps: [{new_sqlite_classes: [Coordinator]} $profile_migration]}} }
    "coordinator-sqlite-v1" => { {migrations: {old_tag: $migration_tag, new_tag: "credential-profiles-sqlite-v1", steps: [$profile_migration]}} }
    "credential-profiles-sqlite-v1" => { {} }
    _ => { error make {msg: "Unknown Worker migration tag; reconcile migration history before deployment"} }
  }
  {
    main_module: "index.js"
    compatibility_date: "2026-11-01"
    # Our own static failure logs only: invocation logs would record request URLs, such as the
    # OAuth callback's code, so they stay off and query strings are redacted regardless.
    observability: {
      enabled: true
      logs: {enabled: true, invocation_logs: false, persist: true}
      redact_query_string: true
    }
    bindings: ([
      {name: APP_PRIVATE_KEY, type: secret_text, text: $private_key}
      {name: WEBHOOK_SECRET, type: secret_text, text: $webhook_secret}
      {name: APP_CLIENT_SECRET, type: secret_text, text: $client_secret}
      {name: VERSION, type: plain_text, text: $version}
      {name: COORDINATOR, type: durable_object_namespace, class_name: Coordinator}
      {name: CREDENTIAL_PROFILES, type: durable_object_namespace, class_name: CredentialProfiles}
      {name: SESSION_CACHE, type: d1, database_id: $SESSION_DATABASE_ID}
    ] | append $profile_binding | append $execution_binding)
  } | merge $migrations
}

export def multipart-body [metadata: record, javascript: binary, wasm: binary, coordinator: binary, runtime: binary, boundary: string] {
  if $boundary !~ '^[A-Za-z0-9-]{16,80}$' { error make {msg: "Invalid multipart boundary"} }
  for module in [$javascript $coordinator $runtime] {
    if ($module | bytes length) == 0 or ($module | bytes length) > 5_000_000 { error make {msg: "Worker JavaScript module size is invalid"} }
  }
  if ($wasm | bytes length) > 20_000_000 or not ($wasm | bytes starts-with 0x[0061736d01000000]) { error make {msg: "Invalid WebAssembly module"} }
  if ($metadata | to json --raw | str length) > 65_536 { error make {msg: "Worker metadata size is invalid"} }
  let parts = [
    {name: metadata, mime: application/json, data: ($metadata | to json --raw | into binary)}
    {name: index.js, mime: application/javascript+module, data: $javascript}
    {name: index_bg.wasm, mime: application/wasm, data: $wasm}
    {name: coordinator.js, mime: application/javascript+module, data: $coordinator}
    {name: runtime.js, mime: application/javascript+module, data: $runtime}
  ]
  let marker = $boundary | into binary
  let crlf = "\r\n"
  let chunks = $parts | each {|part|
    if ($part.data | bytes index-of $marker) >= 0 { error make {msg: "Multipart boundary collision"} }
    let header = $'--($boundary)($crlf)Content-Disposition: form-data; name="($part.name)"; filename="($part.name)"($crlf)Content-Type: ($part.mime)($crlf)($crlf)'
    [($header | into binary) $part.data ($crlf | into binary)] | bytes collect
  }
  $chunks | append ($'--($boundary)--($crlf)' | into binary) | bytes collect
}

def accepted [response: record, operation: string] {
  # Never print full responses: they can contain request headers or secret data.
  let body = if ($response.body | describe) == string {
    if ($response.body | str length) > 1_000_000 { error make {msg: "Cloudflare response size exceeded"} }
    try { $response.body | from json } catch { {} }
  } else { $response.body }
  if ($body | to json --raw | str length) > 1_000_000 { error make {msg: "Cloudflare response size exceeded"} }
  if $response.status < 200 or $response.status >= 300 or not ($body.success? | default false) {
    error make {msg: $"Cloudflare ($operation) failed; HTTP ($response.status)"}
  }
  $body
}

export def current-migration [url: string, authorization: string] {
  let response = try {
    http get --max-time 30sec --redirect-mode error --allow-errors --full --headers {Authorization: $authorization} $url
  } catch { error make {msg: "Worker migration lookup transport failed"} }
  let body = accepted $response migration-lookup
  let script = $body.result?.default_environment?.script?
  if ($script | describe) !~ '^record' or ($script.id? | default "") != "isp-golem-xiv" {
    error make {msg: "Worker migration lookup returned an invalid script"}
  }
  let tag = $script.migration_tag? | default ""
  if ($tag | describe) != string { error make {msg: "Worker migration tag is invalid"} }
  $tag
}

# Only metadata queries, never session rows or remote migrations.
export def validate-session-database [account_api: string, authorization: string] {
  let url = $"($account_api)/d1/database/($SESSION_DATABASE_ID)"
  let headers = {Authorization: $authorization}
  let response = try {
    http get --max-time 30sec --redirect-mode error --allow-errors --full --headers $headers $url
  } catch { error make {msg: "Session database lookup transport failed"} }
  let database = (accepted $response session-database).result?
  if $database.uuid? != $SESSION_DATABASE_ID or $database.name? != "isp-golem-xiv-session-cache" {
    error make {msg: "Session database identity mismatch"}
  }
  let schema = try {
    http post --max-time 30sec --redirect-mode error --allow-errors --full --headers $headers --content-type application/json $"($url)/query" {
      sql: "SELECT name FROM sqlite_schema WHERE name IN ('session_attempts','session_chunks','session_expiry','session_oldest','session_slots') ORDER BY name"
    }
  } catch { error make {msg: "Session schema check transport failed"} }
  let statement = (accepted $schema session-schema).result?.0?
  if not ($statement.success? | default false) or (($statement.results? | default [] | get -o name) != [session_attempts session_chunks session_expiry session_oldest session_slots]) {
    error make {msg: "Session schema missing; apply 0001_session_cache.sql before Worker upload"}
  }
}

export def configure-schedules [url: string, authorization: string] {
  let response = try {
    http put --max-time 30sec --redirect-mode error --allow-errors --full --headers {Authorization: $authorization} --content-type application/json $url [{cron: "* * * * *"}]
  } catch { error make {msg: "Worker cron registration transport failed"} }
  accepted $response schedules | ignore
}

export def upload-worker [url: string, authorization: string, body: binary, boundary: string] {
  let uploaded = try {
    http put --max-time 120sec --redirect-mode error --allow-errors --full --headers {
      Authorization: $authorization
      Content-Type: $"multipart/form-data; boundary=($boundary)"
    } $url $body
  } catch { error make {msg: "Worker upload transport failed; no automatic retry"} }
  accepted $uploaded upload | ignore
}

def main [] {
  if ($env.GITHUB_ACTIONS? | default "") != "true" or ($env.GITHUB_REF? | default "") != "refs/heads/trunk" or ($env.GITHUB_EVENT_NAME? | default "") != "push" {
    error make {msg: "Deployment is restricted to a trunk push in GitHub Actions"}
  }
  let root = $env.FILE_PWD | path join ..
  let account = $env.CLOUDFLARE_ACCOUNT_ID
  if $account !~ '^[a-f0-9]{32}$' { error make {msg: "Invalid Cloudflare account ID"} }
  let version = $env.GITHUB_SHA
  let authorization = $"Bearer ($env.CLOUDFLARE_API_TOKEN)"
  let account_api = $"https://api.cloudflare.com/client/v4/accounts/($account)"
  validate-session-database $account_api $authorization
  let migration_tag = current-migration $"($account_api)/workers/services/isp-golem-xiv" $authorization
  let metadata = deployment-metadata $version $env.APP_PRIVATE_KEY $env.WEBHOOK_SECRET $env.APP_CLIENT_SECRET $migration_tag ($env.CREDENTIAL_PROFILE_PUBLIC_KEY? | default "") ($env.CREDENTIAL_WORKFLOW_SHA? | default "") ($env.CREDENTIAL_SEAT_LOGIN? | default "")
  let javascript = open --raw ($root | path join router build index.js) | into binary
  let wasm = open --raw ($root | path join router build index_bg.wasm)
  let coordinator = open --raw ($root | path join router build coordinator.js) | into binary
  let runtime = open --raw ($root | path join router build runtime.js) | into binary
  let boundary = $"golem-(random uuid)"
  let body = multipart-body $metadata $javascript $wasm $coordinator $runtime $boundary
  let url = $"https://api.cloudflare.com/client/v4/accounts/($account)/workers/scripts/isp-golem-xiv"
  upload-worker $url $authorization $body $boundary
  # Real minute cron drives both daily-plan scanning and retained queue reconciliation.
  configure-schedules $"($url)/schedules" $authorization
  let routed = try {
    http post --max-time 30sec --redirect-mode error --allow-errors --full --headers {
      Authorization: $authorization
    } --content-type application/json $"($url)/subdomain" {enabled: true, previews_enabled: false}
  } catch { error make {msg: "Worker workers.dev routing failed"} }
  accepted $routed routing | ignore
  for attempt in 1..6 {
    let health = try {
      http get --max-time 15sec --redirect-mode error https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/health
    } catch { {} }
    if ($health.app? | default "") == "isp-golem-xiv" and ($health.version? | default "") == $version {
      print $"Deployed isp-golem-xiv at ($version)"
      return
    }
    if $attempt < 6 { sleep 5sec }
  }
  error make {msg: "Uploaded Worker did not report the expected version; inspect production health"}
}
