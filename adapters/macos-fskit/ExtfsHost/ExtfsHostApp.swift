//
// ExtfsHostApp.swift
//
// Minimal host application for the FSKit extension.
//
// In Apple's FSKit model the "host" is a lightweight app/process that (a) hosts
// the filesystem extension(s) and (b) is the thing a user interacts with to
// attach media. For a diagnostics-oriented, read-only ext reader the simplest
// host just launches the extension process so FSKit can instantiate the module.
//
// UNVERIFIED: the exact host <-> FSKit extension wiring (how the host is
// embedded / links its appex, how attach is triggered) must be confirmed on a
// real Mac. This is intentionally the smallest possible foreground app so the
// structure is readable and the extension target carries all the real logic.
//
import SwiftUI

@main
struct ExtfsHostApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}

/// Placeholder UI. The extension does the work; this app exists to be a host.
struct ContentView: View {
    var body: some View {
        Text("extfs (read-only ext2/3/4) — FSKit host app (scaffold, UNVERIFIED)")
            .padding()
    }
}
