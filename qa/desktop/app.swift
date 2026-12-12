// Launch through the same macOS application service as Finder. Keep the returned PID so
// a failing QA run cannot send Quit to a person's instance of the same installed app.
import AppKit

let path = URL(fileURLWithPath: CommandLine.arguments[2]).resolvingSymlinksInPath().standardizedFileURL
switch CommandLine.arguments[1] {
case "launch":
    let config = NSWorkspace.OpenConfiguration()
    config.createsNewApplicationInstance = true
    config.environment = ProcessInfo.processInfo.environment.filter {
        $0.key.hasPrefix("BUDEUL_BROWSER_") || ["DOCKER_HOST", "PODMAN_HOST"].contains($0.key)
    }
    NSWorkspace.shared.openApplication(at: path, configuration: config) { application, error in
        guard let application = application else {
            FileHandle.standardError.write(Data((error?.localizedDescription ?? "Could not launch app").utf8))
            exit(1)
        }
        print(application.processIdentifier)
        exit(0)
    }
    RunLoop.main.run()
case "dock":
    guard let manager = NSRunningApplication(processIdentifier: pid_t(CommandLine.arguments[3])!),
          manager.bundleURL?.resolvingSymlinksInPath().standardizedFileURL == path,
          manager.activationPolicy == .regular,
          let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                   kCGNullWindowID) as? [[String: Any]] else { exit(1) }
    let browsers = Set(CommandLine.arguments.dropFirst(4).compactMap { pid_t($0) })
    var workspaceVisible = false
    for window in windows {
        guard let owner = window[kCGWindowOwnerPID as String] as? pid_t,
              (window[kCGWindowLayer as String] as? Int) == 0 else { continue }
        if browsers.contains(owner) { exit(1) }
        if owner == manager.processIdentifier { workspaceVisible = true }
    }
    guard workspaceVisible else { exit(1) }
case "quit":
    guard let pid = pid_t(CommandLine.arguments[3]),
          let app = NSRunningApplication(processIdentifier: pid),
          app.bundleURL?.resolvingSymlinksInPath().standardizedFileURL == path,
          app.terminate() else { exit(1) }
    let deadline = Date().addingTimeInterval(45)
    while !app.isTerminated {
        guard Date() < deadline else { exit(1) }
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
    }
default:
    exit(2)
}
