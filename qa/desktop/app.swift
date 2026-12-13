// Launch through the same macOS application service as Finder. Keep the returned PID so
// a failing QA run cannot send Quit to a person's instance of the same installed app.
import AppKit

let args = CommandLine.arguments
guard args.count >= 3 else { exit(2) }
let path = URL(fileURLWithPath: args[2]).resolvingSymlinksInPath().standardizedFileURL

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

func testInstance() -> NSRunningApplication {
    guard args.count == 4, let pid = pid_t(args[3]), pid > 0,
          let app = NSRunningApplication(processIdentifier: pid),
          app.bundleURL?.resolvingSymlinksInPath().standardizedFileURL == path,
          !app.isTerminated else { fail("The test app is no longer running at the expected path and PID") }
    return app
}

func onscreenWindows(_ app: NSRunningApplication) -> [[String: Any]] {
    guard let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                  kCGNullWindowID) as? [[String: Any]]
    else { fail("Could not check the test app's windows") }
    return windows.filter { ($0[kCGWindowOwnerPID as String] as? pid_t) == app.processIdentifier }
}

switch args[1] {
case "launch":
    guard args.count == 3 || (args.count == 4 && args[3] == "--show-window") else { exit(2) }
    let show = args.count == 4
    guard let bundle = Bundle(url: path), let identifier = bundle.bundleIdentifier,
          ProcessInfo.processInfo.environment["BUDEUL_BROWSER_DESKTOP_HOME"]?.hasPrefix("/") == true
    else { fail("Expected an app bundle and an isolated absolute desktop home") }
    // Older packages open their own window even when Launch Services is
    // asked not to activate them. Never start such an app in background QA.
    if !show && bundle.object(forInfoDictionaryKey: "LSUIElement") as? Bool != true {
        fail("Background QA requires a package with LSUIElement enabled")
    }
    let existing = Set(NSRunningApplication.runningApplications(withBundleIdentifier: identifier).map(\.processIdentifier))
    let config = NSWorkspace.OpenConfiguration()
    config.createsNewApplicationInstance = true
    config.activates = show
    config.hides = !show
    config.addsToRecentItems = false
    // A user's icon launch has no extra flags. The normal agent mode
    // creates a real window, so local QA must ask for a hidden test host.
    // Keep --background too so older packages still run unattended.
    config.arguments = show ? [] : ["--qa-hidden", "--background"]
    config.environment = ProcessInfo.processInfo.environment.filter {
        $0.key.hasPrefix("BUDEUL_BROWSER_") || ["DOCKER_HOST", "PODMAN_HOST"].contains($0.key)
    }
    NSWorkspace.shared.openApplication(at: path, configuration: config) { application, error in
        guard let application else { fail(error?.localizedDescription ?? "Could not launch app") }
        guard !existing.contains(application.processIdentifier),
              application.bundleURL?.resolvingSymlinksInPath().standardizedFileURL == path
        else { fail("Launch Services did not return a new instance of the test bundle") }
        print(application.processIdentifier)
        exit(0)
    }
    RunLoop.main.run()
case "hidden":
    let manager = testInstance()
    guard !manager.isActive, manager.activationPolicy != .regular else {
        fail("The background test app was activated or appeared in the Dock")
    }
    guard onscreenWindows(manager).isEmpty else { fail("The background test app displayed a window") }
case "dock":
    let manager = testInstance()
    guard manager.activationPolicy == .regular else { fail("The visible test app has no Dock entry") }
    // The browser and its tab views share one top-level window. Ignore tiny
    // auxiliary surfaces and unrelated apps, including another installation.
    let workspaces = onscreenWindows(manager).filter { window in
        guard (window[kCGWindowLayer as String] as? Int) == 0,
              let bounds = window[kCGWindowBounds as String] as? [String: NSNumber],
              let width = bounds["Width"], let height = bounds["Height"] else { return false }
        return width.intValue >= 320 && height.intValue >= 180
    }
    guard workspaces.count == 1 else { fail("Expected exactly one browser window") }
case "quit":
    let app = testInstance()
    guard app.terminate() else { fail("Could not terminate the test app") }
    let deadline = Date().addingTimeInterval(45)
    while !app.isTerminated {
        guard Date() < deadline else { exit(1) }
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
    }
default:
    exit(2)
}
