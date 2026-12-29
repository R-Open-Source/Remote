import ReplayKit
import UIKit

/// The system starts broadcasting only when the user taps its visible control.
final class BroadcastSheet: UIViewController {
    var cancel: (() -> Void)?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let title = UILabel()
        title.text = "共享此设备的屏幕"
        title.font = .preferredFont(forTextStyle: .title2)
        let body = UILabel()
        body.text = "点击下方系统按钮，选择 Remote 并开始直播。\n返回这里核对设备指纹，确认后对方才能看到画面。"
        body.font = .preferredFont(forTextStyle: .body)
        body.textColor = .secondaryLabel
        body.textAlignment = .center
        body.numberOfLines = 0
        let picker = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 56, height: 56))
        picker.preferredExtension = (Bundle.main.bundleIdentifier ?? "") + ".broadcast"
        picker.showsMicrophoneButton = false
        picker.accessibilityLabel = "选择 Remote 屏幕直播"
        let button = UIButton(type: .system)
        button.setTitle("取消共享", for: .normal)
        button.addAction(UIAction { [weak self] _ in self?.cancel?() }, for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [title, body, picker, button])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 20
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            picker.widthAnchor.constraint(equalToConstant: 56), picker.heightAnchor.constraint(equalToConstant: 56),
            stack.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 24),
            stack.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -24),
            stack.centerYAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerYAnchor)
        ])
    }
}
