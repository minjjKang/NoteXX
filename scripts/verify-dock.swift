import AppKit

let appURL = URL(fileURLWithPath: CommandLine.arguments[1]).standardizedFileURL
let app = Bundle(url: appURL)!
let name = app.object(forInfoDictionaryKey: "NSDockTilePlugIn") as! String
let bundle = Bundle(url: app.builtInPlugInsURL!.appendingPathComponent(name))!
let plugin = (bundle.principalClass as! NSObject.Type).init() as! NSDockTilePlugIn
let application = NSApplication.shared
application.setActivationPolicy(.accessory)
plugin.setDockTile(application.dockTile)
let menu = plugin.dockMenu!()!
precondition(menu.items.map(\.title) == ["Light", "Pro"])

// Capture launch requests in this test process without opening the user's documents.
var launches: [[String]] = []
let capture: @convention(block) (NSWorkspace, NSURL, NSWorkspace.OpenConfiguration, AnyObject?) -> Void = {
    _, url, config, _ in
    precondition((url as URL).standardizedFileURL.path == appURL.path)
    launches.append(config.arguments)
}
let method = class_getInstanceMethod(NSWorkspace.self,
    #selector(NSWorkspace.openApplication(at:configuration:completionHandler:)))!
let original = method_setImplementation(method, imp_implementationWithBlock(capture))
defer { method_setImplementation(method, original) }
menu.performActionForItem(at: 0)
menu.performActionForItem(at: 1)
precondition(launches == [["--light"], ["--pro"]])
plugin.setDockTile(nil)
precondition(plugin.dockMenu!() == nil)
print("NoteXX Dock plug-in tests passed")
