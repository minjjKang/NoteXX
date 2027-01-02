#if SPARKLE
    import AppKit
    import Combine
    import Sparkle

    final class Updates: NSObject, NSMenuItemValidation, ObservableObject {
        private let controller = SPUStandardUpdaterController(
            startingUpdater: false, updaterDelegate: nil, userDriverDelegate: nil)

        func start() {
            controller.startUpdater()
        }

        func addMenuItems(to menu: NSMenu) {
            menu.item(
                "업데이트 확인…", #selector(SPUStandardUpdaterController.checkForUpdates(_:)), target: controller)
            menu.item("자동 업데이트", #selector(toggle), target: self)
        }

        var automatic: Bool {
            get { controller.updater.automaticallyChecksForUpdates }
            set {
                objectWillChange.send()
                controller.updater.automaticallyChecksForUpdates = newValue
                controller.updater.automaticallyDownloadsUpdates = newValue
            }
        }

        func check() { controller.checkForUpdates(nil) }

        @objc private func toggle(_ sender: NSMenuItem) { automatic.toggle() }

        func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
            menuItem.state = controller.updater.automaticallyChecksForUpdates ? .on : .off
            return true
        }
    }
#endif
