#if SPARKLE
    import AppKit
    import Sparkle

    final class Updates: NSObject, NSMenuItemValidation {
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

        @objc private func toggle(_ sender: NSMenuItem) {
            let updater = controller.updater
            let enable = !updater.automaticallyChecksForUpdates
            updater.automaticallyChecksForUpdates = enable
            updater.automaticallyDownloadsUpdates = enable
        }

        func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
            menuItem.state = controller.updater.automaticallyChecksForUpdates ? .on : .off
            return true
        }
    }
#endif
