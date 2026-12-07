# Text a person reads, in English. Every message here exists in every other catalog too.
version = { $name } { $version }
usage =
    Usage: { $name } <command>
      version                 show the version
      config check <file>     check radixd.toml without applying it
unknown-command = Unknown command: { $command }. Run "{ $name } help" for the list.
config-read-failed = Could not read { $path }: { $reason }
config-invalid = { $path } was not accepted: { $reason }. Nothing was changed; fix the file and run the check again.
config-ok = { $path } is valid.
config-origin-file = file
config-origin-env = environment
config-origin-default = default
config-warnings = { $count ->
    [one] One combination deserves a look (the node will still start):
   *[other] { $count } combinations deserve a look (the node will still start):
}
warning-validator-index = Validator with indices on: more disk and memory on the machine that must not miss proposals. Full nodes answer queries.
warning-validator-serves-public = Validator serving others: reads, preview and sync compete with consensus. Serve from a full node.
warning-validator-public-http = Validator with the HTTPS port open: an exposed port on the machine that must not miss proposals.
warning-validator-archive = Validator with the Archive option: full history belongs on a full node.
warning-validator-relay = Validator running a relay: relay traffic competes with consensus.
warning-validator-snapshots = Validator taking snapshots: disk and network work that competes with consensus.
warning-serve-without-index = Serving others without indices: only preview, the light protocol, subscriptions and sync are offered.
warning-http-without-index = HTTPS port open without indices: the Gateway-compatible routes have nothing to read.
warning-destinations-unused = Upload destinations are set but the Archive option is off, so nothing is uploaded.
warning-archive-without-destination = Archive option on with no destination: history stays on this machine only.
