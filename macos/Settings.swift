// SPDX-License-Identifier: AGPL-3.0-only
import AppKit
import SwiftUI

// The menu and the settings window both edit this object. Pausing and
// previewing the waiting pose are deliberately limited to this session.
final class PetSettings: ObservableObject {
    static let sizes = [("小", 152), ("中", 190), ("大", 224)]
    let names: [String]
    private let defaults: UserDefaults
    var changed: (() -> Void)?

    @Published var tracking: TrackingSettings {
        didSet { save(tracking, for: "tracking") }
    }
    @Published private var schedule: RestSchedule? {
        didSet {
            if let schedule { save(schedule, for: "restSchedule") }
            else { defaults.removeObject(forKey: "restSchedule"); changed?() }
        }
    }
    @Published private var characters: [String:CharacterDetails] {
        didSet { save(characters, for: "characters") }
    }

    var rest: RestSchedule {
        get { schedule ?? RestSchedule(columbia: names[skin] == "哥伦比亚喵") }
        set {
            var adjusted = newValue
            adjusted.order(after: rest, sit: sit)
            schedule = adjusted
        }
    }
    func appearance(_ index: Int) -> CharacterDetails {
        characters[names[index]] ?? CharacterDetails(index: index)
    }
    var detail: CharacterDetails {
        get { appearance(skin) }
        set { characters[names[skin]] = newValue }
    }
    func resetDetail() { characters.removeValue(forKey: names[skin]) }
    func resetRest() {
        sit = true
        schedule = nil
    }

    private func save<T: Encodable>(_ value: T, for key: String) {
        if let data = try? JSONEncoder().encode(value) { defaults.set(data, forKey: key) }
        changed?()
    }

    @Published var skin: Int {
        didSet {
            defaults.set(names[skin], forKey: "selectedSkin")
            changed?()
        }
    }
    @Published var points: Int {
        didSet {
            defaults.set(points, forKey: "canvasPoints")
            changed?()
        }
    }
    @Published var follow = true { didSet { changed?() } }
    @Published var loading = false { didSet { changed?() } }
    @Published var roll: Bool {
        didSet {
            defaults.set(roll, forKey: "rollOnScroll")
            changed?()
        }
    }
    @Published var sit: Bool {
        didSet {
            defaults.set(sit, forKey: "sitOnIdle")
            if sit, let schedule { rest = schedule } else { changed?() }
        }
    }
    @Published var volume: Bool {
        didSet {
            defaults.set(volume, forKey: "volumeActions")
            changed?()
        }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        func saved<T: Decodable>(_ key: String, _ type: T.Type) -> T? {
            guard let data = defaults.data(forKey: key) else { return nil }
            return try? JSONDecoder().decode(type, from: data)
        }
        tracking = saved("tracking", TrackingSettings.self) ?? TrackingSettings()
        schedule = saved("restSchedule", RestSchedule.self)
        characters = saved("characters", [String:CharacterDetails].self) ?? [:]
        var skins = [String]()
        while let name = miaostep_name(UInt32(skins.count)) {
            skins.append(String(cString: name))
        }
        names = skins
        let preferred = defaults.string(forKey: "selectedSkin")
        skin = skins.firstIndex(where: { $0 == preferred }) ?? 0
        let stored = defaults.integer(forKey: "canvasPoints")
        points = Self.sizes.first(where: { $0.1 == stored })?.1 ?? 224
        roll = defaults.object(forKey: "rollOnScroll") as? Bool ?? true
        sit = defaults.object(forKey: "sitOnIdle") as? Bool ?? true
        volume = defaults.object(forKey: "volumeActions") as? Bool ?? true
    }
}

private struct SkinOption: View {
    let name: String
    let index: Int
    let detail: CharacterDetails
    let selected: Bool
    let choose: () -> Void

    var body: some View {
        Button(action: choose) {
            VStack(spacing: 3) {
                CharacterPreview(index: index, details: detail, pose: name == "小黑喵" ? 0 : 1, angle: 0, small: true)
                    .equatable()
                Text(name).font(.system(size: 12, weight: selected ? .semibold : .regular))
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10)
            .background(selected ? Color.accentColor.opacity(0.09) : Color(nsColor: .controlBackgroundColor))
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay {
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(selected ? Color.accentColor : Color.primary.opacity(0.10),
                                  lineWidth: selected ? 2 : 1)
            }
            .overlay(alignment: .topTrailing) {
                if selected {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.accentColor).padding(8)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct SettingsView: View {
    @ObservedObject var settings: PetSettings
    @State private var tab = 0

    var body: some View {
        VStack(spacing: 0) {
            Picker("设置分类", selection: $tab) {
                Text("常规").tag(0)
                Text("鼠标跟随").tag(1)
                Text("转向与滚动").tag(4)
                Text("待机休息").tag(2)
                Text("角色细节").tag(3)
            }
            .pickerStyle(.segmented).labelsHidden()
            .padding(.horizontal, 22).padding(.vertical, 12)
            Divider()
            switch tab {
            case 1: FollowView(settings: settings)
            case 4: TurningView(settings: settings)
            case 2: RestView(settings: settings)
            case 3: DetailsView(settings: settings)
            default: general
            }
        }
        .toggleStyle(.switch)
        .formStyle(.grouped)
        .scrollIndicators(.visible)
        .frame(width: 540, height: 610)
    }

    private var general: some View {
        Form {
            Section("角色") {
                HStack(spacing: 10) {
                    ForEach(settings.names.indices, id: \.self) { index in
                        SkinOption(name: settings.names[index], index: index, detail: settings.appearance(index), selected: settings.skin == index) {
                            settings.skin = index
                        }
                    }
                }
                .padding(.vertical, 3)
                Picker("角色大小", selection: $settings.points) {
                    ForEach(PetSettings.sizes, id: \.1) { size in
                        Text(size.0).tag(size.1)
                    }
                }
                .pickerStyle(.segmented)
                .fixedSize(horizontal: false, vertical: true)
                SettingRow("落地阴影", $settings.tracking.shadow, 0...1.5, 0.05)
            }
            Section("跟随与动作") {
                Toggle("跟随鼠标", isOn: $settings.follow)
                Toggle("滚动时翻滚", isOn: $settings.roll)
                Toggle("静止后坐下", isOn: $settings.sit)
                Toggle("调节音量时做动作", isOn: $settings.volume)
                Toggle("演示等待动作", isOn: $settings.loading)
            }
        }
    }
}

final class SettingsWindow: NSWindow {
    init(settings: PetSettings) {
        let view = NSHostingController(rootView: SettingsView(settings: settings))
        super.init(contentRect: .zero, styleMask: [.titled, .closable, .miniaturizable],
                   backing: .buffered, defer: false)
        title = "喵步设置"
        isReleasedWhenClosed = false
        collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        contentViewController = view
        setContentSize(view.view.fittingSize)
        center()
    }

    func present() {
        if isMiniaturized { deminiaturize(nil) }
        NSApp.activate()
        makeKeyAndOrderFront(nil)
    }

    override func cancelOperation(_ sender: Any?) { performClose(sender) }
}
