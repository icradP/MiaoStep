// SPDX-License-Identifier: AGPL-3.0-only
import SwiftUI

struct TrackingSettings: Codable {
    var speed = 1.0, gap = 0.0, delay = 42.0, turn = 1.24
    var dashMin = 480.0, dashSpeed = 1.0, start = 2.5, stand = 3.5
    var rollSpeed = 1.0, shadow = 1.0
    // Optional so settings saved before the position picker still decode.
    var position: Int?
    var homeSpeed: Double?
    var homeWait: Double?
    var idlePosition: Int?
    var idleGap: Double?
    var wheelMode: Int?
    var reverseWheel: Bool?
    var shakeFall: Bool?
    static let positions = ["自动跟随", "右侧  →", "右下  ↘", "下方  ↓", "左下  ↙",
                            "左侧  ←", "左上  ↖", "上方  ↑", "右上  ↗"]
}

struct RestSchedule: Codable {
    var sitAfter = 6.0, stretchAfter = 10.1, lieAfter = 13.0, sleepAfter = 40.0
    var stretchDuration = 2.8, sleepBlend = 1.2, napAfter = 3.25
    var wakeDistance = 5.0, wakeDuration = 2.8
    var stretch = true, lie = true, sleep = true, quickNap = true, sleepFx = true
    var signature = false

    init(columbia: Bool) {
        if columbia { sitAfter = 3.2; napAfter = 8 }
    }

    // Keep the edited time. Move only conflicting, enabled neighbours.
    // The timer always starts at the last pointer action.
    mutating func order(after old: RestSchedule, sit: Bool) {
        let keys: [WritableKeyPath<RestSchedule, Double>] = [\.sitAfter, \.stretchAfter, \.lieAfter, \.sleepAfter]
        let active = [sit, stretch, lie, sleep]
        let changed = keys.firstIndex { self[keyPath: $0] != old[keyPath: $0] } ?? 0
        var next = self[keyPath: keys[changed]]
        for i in (0..<changed).reversed() where active[i] {
            self[keyPath: keys[i]] = min(self[keyPath: keys[i]], next - 0.5)
            next = self[keyPath: keys[i]]
        }
        var previous = 0.0
        for i in keys.indices where active[i] {
            self[keyPath: keys[i]] = max(previous + 0.5, self[keyPath: keys[i]])
            previous = self[keyPath: keys[i]]
        }
    }
}

struct CharacterDetails: Codable, Equatable {
    var head = 1.0, eyes = 1.0, ears = 1.0, torso = 1.0, height = 1.0
    var legs = 1.0, paws = 1.0, tail = 1.0, tailWidth = 1.0, sway = 1.0, tailSway = 1.0
    var fur: UInt32
    var eye: UInt32
    var blink = true, earMotion = true

    init(index: Int) {
        fur = miaostep_default_color(UInt32(index), 0)
        eye = miaostep_default_color(UInt32(index), 1)
    }

    var bridge: MiaoDetails {
        MiaoDetails(head: Float(head), eyes: Float(eyes), ears: Float(ears), torso: Float(torso),
                    height: Float(height), legs: Float(legs), paws: Float(paws),
                    tail: Float(tail), tailWidth: Float(tailWidth),
                    sway: Float(sway), tailSway: Float(tailSway), fur: fur, eye: eye,
                    blink: blink ? 1 : 0, earMotion: earMotion ? 1 : 0)
    }
}

extension PetSettings {
    var behavior: MiaoBehavior {
        let t = tracking, r = rest
        return MiaoBehavior(speed: Float(t.speed), gap: Float(t.gap), delay: Float(t.delay),
                            turn: Float(t.turn), dashMin: Float(t.dashMin), dashSpeed: Float(t.dashSpeed),
                            start: Float(t.start), stand: Float(t.stand), sitAfter: Float(r.sitAfter),
                            stretchAfter: Float(r.stretchAfter), stretchDuration: Float(r.stretchDuration),
                            lieAfter: Float(r.lieAfter), sleepAfter: Float(r.sleepAfter),
                            sleepBlend: Float(r.sleepBlend), napAfter: Float(r.napAfter),
                            wakeDistance: Float(r.wakeDistance), wakeDuration: Float(r.wakeDuration),
                            shadow: Float(t.shadow), rollSpeed: Float(t.rollSpeed),
                            homeSpeed: Float(t.homeSpeed ?? 90), homeWait: Float(t.homeWait ?? 0.46),
                            idleGap: Float(t.idleGap ?? 0),
                            stretch: r.stretch ? 1 : 0, lie: r.lie ? 1 : 0, sleep: r.sleep ? 1 : 0,
                            quickNap: r.quickNap ? 1 : 0, sleepFx: r.sleepFx ? 1 : 0,
                            signature: r.signature ? 1 : 0, position: UInt8(clamping: t.position ?? 0),
                            shakeFall: (t.shakeFall ?? true) ? 1 : 0,
                            idlePosition: UInt8(clamping: t.idlePosition ?? 0))
    }
}

// Accept exact values as well as pointer input. Commit the field in one
// operation so typing "120" does not move neighbouring timers three times.
struct SettingRow: View {
    let title: String
    @Binding var value: Double
    let range: ClosedRange<Double>
    let step: Double
    let unit: String
    var enabled: Binding<Bool>?
    @State private var editing: String?
    @FocusState private var focused: Bool

    init(_ title: String, _ value: Binding<Double>, _ range: ClosedRange<Double>,
         _ step: Double = 0.01, _ unit: String = "×", enabled: Binding<Bool>? = nil) {
        self.title = title
        self._value = value
        self.range = range
        self.step = step
        self.unit = unit
        self.enabled = enabled
    }

    private var shown: String { value.formatted(.number.precision(.fractionLength(0...2))) }
    private func commit() {
        guard let text = editing else { return }
        editing = nil
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if let n = Double(cleaned) ?? (try? Double(cleaned, format: .number)), n.isFinite {
            value = min(range.upperBound, max(range.lowerBound, (n * 100).rounded() / 100))
        }
    }

    var body: some View {
        HStack(spacing: 10) {
            if let enabled {
                Toggle(title, isOn: enabled).toggleStyle(.checkbox).frame(width: 102, alignment: .leading)
            } else {
                Text(title).frame(width: 102, alignment: .leading)
            }
            Group {
                Slider(value: Binding(get: { value }, set: { v in
                    let rounded = (v / step).rounded() * step
                    value = min(range.upperBound, max(range.lowerBound, (rounded * 100).rounded() / 100))
                }), in: range)
                    .labelsHidden().accessibilityLabel(title)
                    .frame(maxWidth: .infinity)
                TextField(title, text: Binding(get: { editing ?? shown }, set: { editing = $0 }))
                    .labelsHidden().textFieldStyle(.roundedBorder)
                    .frame(width: 56).monospacedDigit().multilineTextAlignment(.trailing)
                    .focused($focused).onSubmit { commit(); focused = false }
                    .onChange(of: focused) { _, focus in if !focus { commit() } }
                    .onDisappear { commit() }
                    .accessibilityLabel(title + "数值")
                Stepper(title, value: $value, in: range, step: step).labelsHidden()
                Text(unit).font(.caption).foregroundStyle(.secondary).frame(width: 29, alignment: .leading)
            }
            .disabled(enabled?.wrappedValue == false)
        }
    }
}

struct FollowView: View {
    @ObservedObject var settings: PetSettings
    var body: some View {
        Form {
            Section {
                SettingRow("跟随速度", $settings.tracking.speed, 0.4...2, 0.05)
                Picker("跟随落点", selection: Binding(
                    get: { settings.tracking.position ?? 0 },
                    set: { choice in
                        var next = settings.tracking
                        next.position = choice
                        if choice != 0 && next.gap == 0 { next.gap = 80 }
                        settings.tracking = next
                    }
                )) {
                    ForEach(TrackingSettings.positions.indices, id: \.self) { index in
                        Text(TrackingSettings.positions[index]).tag(index)
                    }
                }
                SettingRow("跟随距离", $settings.tracking.gap, 0...160, 1, "点")
                SettingRow("跟随延迟", $settings.tracking.delay, 0...140, 1, "毫秒")
            } header: { Text("鼠标跟随") } footer: {
                if settings.tracking.position ?? 0 == 0 {
                    Text("小猫走到鼠标移动方向的后方。距离为额外间距，选固定方位可让它始终停在同一侧。")
                } else {
                    Text("方位以鼠标为中心，距离量到小猫脚下。点击或拖动时会靠近指针，松开后走回设定位置。")
                }
            }
            Section("起步与追赶") {
                SettingRow("站立起步距离", $settings.tracking.start, 0...12, 0.5, "像素")
                SettingRow("坐下起身距离", $settings.tracking.stand, 0...25, 0.5, "像素")
                SettingRow("远距追赶门槛", $settings.tracking.dashMin, 240...1200, 10, "单位")
                    .help("鼠标快速移动超过门槛时触发飞扑。中号下 1 单位等于 1 个屏幕点。")
                SettingRow("追赶速度", $settings.tracking.dashSpeed, 0.75...1.5, 0.05)
            }
            Button("恢复跟随默认值") {
                let old = settings.tracking
                settings.tracking = TrackingSettings(turn: old.turn, rollSpeed: old.rollSpeed, shadow: old.shadow,
                    homeSpeed: old.homeSpeed, homeWait: old.homeWait, idlePosition: old.idlePosition,
                    idleGap: old.idleGap, wheelMode: old.wheelMode,
                    reverseWheel: old.reverseWheel, shakeFall: old.shakeFall)
            }
        }
    }
}

struct TurningView: View {
    @ObservedObject var settings: PetSettings

    var body: some View {
        Form {
            Section {
                SettingRow("移动转身速度", $settings.tracking.turn, 0.4...2, 0.01)
                Picker("待机落点", selection: Binding(
                    get: { settings.tracking.idlePosition ?? 0 },
                    set: { settings.tracking.idlePosition = $0 }
                )) {
                    Text("角色默认").tag(0)
                    ForEach(1..<TrackingSettings.positions.count, id: \.self) { index in
                        Text(TrackingSettings.positions[index]).tag(index)
                    }
                }
                SettingRow("待机距离", Binding(
                    get: { settings.tracking.idleGap ?? 0 },
                    set: { settings.tracking.idleGap = $0 }
                ), 0...160, 1, "点")
                SettingRow("回正速度", Binding(
                    get: { settings.tracking.homeSpeed ?? 90 },
                    set: { settings.tracking.homeSpeed = $0 }
                ), 60...300, 5, "°/秒")
                SettingRow("回正等待", Binding(
                    get: { settings.tracking.homeWait ?? 0.46 },
                    set: { settings.tracking.homeWait = $0 }
                ), 0.3...2, 0.01, "秒")
            } header: { Text("转身与回正") } footer: {
                Text("停下后直接绕到待机落点，站稳再坐下。方位以鼠标为中心，距离量到脚下，0 表示自动。移动时仍按“鼠标跟随”设置。")
            }
            Section {
                Toggle("滚动时翻滚", isOn: $settings.roll)
                Group {
                    Picker("触发方向", selection: Binding(
                        get: { settings.tracking.wheelMode ?? 0 },
                        set: { settings.tracking.wheelMode = $0 }
                    )) {
                        Text("双向").tag(0)
                        Text("仅向上").tag(1)
                        Text("仅向下").tag(2)
                    }.pickerStyle(.segmented)
                    Toggle("反转翻滚方向", isOn: Binding(
                        get: { settings.tracking.reverseWheel ?? false },
                        set: { settings.tracking.reverseWheel = $0 }
                    ))
                    SettingRow("翻滚速度", $settings.tracking.rollSpeed, 0.5...2, 0.05)
                }.disabled(!settings.roll)
            } header: { Text("滚轮与触控板") } footer: {
                Text("只改变小猫的动作，系统滚动方向和速度保持不变。")
            }
            Section {
                Toggle("快速来回摇动时晕倒", isOn: Binding(
                    get: { settings.tracking.shakeFall ?? true },
                    set: { settings.tracking.shakeFall = $0 }
                ))
            } footer: { Text("需要连续大幅往返。关闭后仍可轻摇逗猫。") }
            Button("恢复转向与滚动默认值") {
                var next = settings.tracking
                next.turn = 1.24
                next.homeSpeed = nil
                next.homeWait = nil
                next.idlePosition = nil
                next.idleGap = nil
                next.rollSpeed = 1
                next.wheelMode = nil
                next.reverseWheel = nil
                next.shakeFall = nil
                settings.tracking = next
                settings.roll = true
            }
        }
    }
}

struct RestView: View {
    @ObservedObject var settings: PetSettings
    var body: some View {
        Form {
            Section {
                SettingRow("坐下", $settings.rest.sitAfter, 1...60, 0.1, "秒", enabled: $settings.sit)
                SettingRow("伸懒腰", $settings.rest.stretchAfter, 2...120, 0.1, "秒", enabled: $settings.rest.stretch)
                SettingRow("趴下", $settings.rest.lieAfter, 3...180, 0.1, "秒", enabled: $settings.rest.lie)
                SettingRow("睡觉", $settings.rest.sleepAfter, 4...600, 0.5, "秒", enabled: $settings.rest.sleep)
            } header: { Text("鼠标静止后") } footer: {
                Text("所有时间都从停下时算起。相邻动作至少间隔 0.5 秒，冲突时会自动调整。取消勾选可跳过该动作。")
            }
            Section("动作与唤醒") {
                SettingRow("伸展时长", $settings.rest.stretchDuration, 1.4...5.6, 0.05, "秒")
                SettingRow("入睡过渡", $settings.rest.sleepBlend, 0.5...3, 0.05, "秒")
                SettingRow("移动唤醒距离", $settings.rest.wakeDistance, 1...50, 1, "像素")
                SettingRow("轻推醒来时长", $settings.rest.wakeDuration, 1.4...5.6, 0.05, "秒")
                SettingRow("短醒后再睡", $settings.rest.napAfter, 3...20, 0.1, "秒", enabled: $settings.rest.quickNap)
                Toggle("睡眠飘字", isOn: $settings.rest.sleepFx)
                Toggle("坐下后展示招牌动作", isOn: $settings.rest.signature)
            }
            Button("恢复待机默认值") { settings.resetRest() }
        }
    }
}

// The same renderer supplies both the live pet and this independent pose preview.
struct CharacterPreview: View, Equatable {
    let index: Int
    let details: CharacterDetails
    let pose: Int
    let angle: Double
    var small = false

    private var image: CGImage? {
        let frame = miaostep_preview(UInt32(index), details.bridge, UInt32(pose), Float(angle * .pi / 180))
        let n = Int(frame.pixels)
        guard let pixels = frame.data,
              let provider = CGDataProvider(data: Data(bytes: pixels, count: n * n * 4) as CFData) else { return nil }
        return CGImage(width: n, height: n, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: n * 4,
                       space: CGColorSpace(name: CGColorSpace.sRGB)!,
                       bitmapInfo: [.byteOrder32Little, CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue)],
                       provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    var body: some View {
        if let image {
            Image(decorative: image, scale: 1).resizable().interpolation(.high)
                .frame(width: small ? 110 : 166, height: small ? 110 : 166)
                .frame(width: small ? 116 : 172, height: small ? 84 : 146).clipped()
        }
    }
}

private struct ColorChoice: View {
    let title: String
    @Binding var rgb: UInt32
    var body: some View {
        ColorPicker(title, selection: Binding(get: {
            Color(red: Double((rgb >> 16) & 255) / 255, green: Double((rgb >> 8) & 255) / 255, blue: Double(rgb & 255) / 255)
        }, set: { newColor in
            guard let c = NSColor(newColor).usingColorSpace(.sRGB) else { return }
            func channel(_ f: CGFloat) -> UInt32 { UInt32((max(0, min(f, 1)) * 255).rounded()) }
            rgb = (channel(c.redComponent) << 16) | (channel(c.greenComponent) << 8) | channel(c.blueComponent)
        }), supportsOpacity: false)
    }
}

struct DetailsView: View {
    @ObservedObject var settings: PetSettings
    @State private var pose = 0
    @State private var yaw = 0.0
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                CharacterPreview(index: settings.skin, details: settings.detail, pose: pose, angle: yaw).equatable()
                VStack(alignment: .leading, spacing: 12) {
                    Picker("角色", selection: $settings.skin) {
                        ForEach(settings.names.indices, id: \.self) { index in
                            Text(settings.names[index]).tag(index)
                        }
                    }
                    Picker("预览姿势", selection: $pose) {
                        ForEach(Array(["站立", "招牌", "伸展", "趴下", "睡觉"].enumerated()), id: \.offset) { i, name in
                            Text(name).tag(i)
                        }
                    }.pickerStyle(.segmented).labelsHidden()
                    HStack {
                        Image(systemName: "rotate.3d").foregroundStyle(.secondary)
                        Slider(value: Binding(get: { yaw }, set: { yaw = ($0 / 5).rounded() * 5 }), in: -180...180)
                            .labelsHidden().accessibilityLabel("预览角度")
                        Button("\(Int(yaw))°") { yaw = 0 }.buttonStyle(.borderless)
                            .monospacedDigit().frame(width: 46).help("回到正面")
                    }
                    HStack {
                        Text("仅保存到当前角色").font(.caption).foregroundStyle(.secondary)
                        Spacer()
                        Button("恢复原貌") { settings.resetDetail() }.controlSize(.small)
                    }
                }
            }
            .padding(.horizontal, 22).padding(.vertical, 8)
            Divider()
            Form {
                Section("配色与五官") {
                    HStack(spacing: 44) {
                        ColorChoice(title: "毛色", rgb: $settings.detail.fur)
                        ColorChoice(title: "眼睛", rgb: $settings.detail.eye)
                    }
                    SettingRow("头部大小", $settings.detail.head, 0.82...1.18)
                    SettingRow("眼睛大小", $settings.detail.eyes, 0.72...1.22)
                    SettingRow("耳朵大小", $settings.detail.ears, 0.7...1.35)
                }
                Section("身体与尾巴") {
                    SettingRow("身体宽度", $settings.detail.torso, 0.8...1.22)
                    SettingRow("身高比例", $settings.detail.height, 0.8...1.2)
                    SettingRow("腿部粗细", $settings.detail.legs, 0.7...1.35)
                    SettingRow("爪子大小", $settings.detail.paws, 0.75...1.3)
                    SettingRow("尾巴长度", $settings.detail.tail, 0.5...1.3)
                    SettingRow("尾巴粗细", $settings.detail.tailWidth, 0.6...1.4)
                }
                Section("待机细节") {
                    Toggle("自然眨眼", isOn: $settings.detail.blink)
                    Toggle("耳朵轻动", isOn: $settings.detail.earMotion)
                    SettingRow("身体轻摇", $settings.detail.sway, 0...2, 0.05)
                    SettingRow("摆尾幅度", $settings.detail.tailSway, 0...2, 0.05)
                }
            }.id(settings.skin)
        }
    }
}
