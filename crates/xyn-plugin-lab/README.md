# Xyn Plugin Lab

The build registry inspects complete x86_64 Linux VST3 directories. Their stable
identity is the scanner's SHA-256 over paths and bytes in the entire bundle,
including resources and moduleinfo. This does not attest that a plugin is safe
or executable. Paths, source commits and build metadata never trigger a scan.

Use absolute, symlink-free paths. For a drop directory, build in a separate
staging directory and rename the finished bundle into the drop directory on
the same filesystem. Poll with one monotonically nondecreasing clock. Two
matching observations must span the configured settle interval. Use clock
ticks at least as large as the last persisted registration after loading a
registry. An inotify adapter can call the same registration API after
`IN_MOVED_TO` and again after the settle interval. Polling alone does not prove
how a directory arrived, so keep the staging convention.

The registry stores immutable metadata. The caller is responsible for retaining
artifacts and checking the content hash when resolving a record to a bundle.
