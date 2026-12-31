@preconcurrency import AVFoundation
import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// Read QR codes only. The native core displays the target for confirmation
/// before making any Route connection. No platform URL handler is involved.
final class LinkScanner: UIViewController, AVCaptureMetadataOutputObjectsDelegate, PHPickerViewControllerDelegate {
    var onLink: ((String) -> Void)?
    private let session = AVCaptureSession()
    private let cameraQueue = DispatchQueue(label: "remote.qr.capture")
    private let preview = AVCaptureVideoPreviewLayer()
    private let imageArea = UIView()
    private let hint = UILabel()
    private let pick = UIButton(type: .system)
    private var active = false
    private var reading = false
    private var finished = false
    private var configured = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.05, green: 0.11, blue: 0.20, alpha: 1)
        hint.font = .preferredFont(forTextStyle: .body)
        hint.textAlignment = .center
        hint.textColor = .white
        hint.numberOfLines = 0
        hint.text = "将管理员提供的 Reign 连接码放在画面中央"
        preview.videoGravity = .resizeAspectFill
        imageArea.layer.addSublayer(preview)
        imageArea.clipsToBounds = true
        imageArea.layer.cornerRadius = 16
        pick.configuration = .filled()
        pick.setTitle("从图片识别", for: .normal)
        pick.addTarget(self, action: #selector(chooseImage), for: .touchUpInside)
        let cancel = UIButton(type: .system)
        cancel.setTitle("取消", for: .normal)
        cancel.tintColor = .white
        cancel.addTarget(self, action: #selector(close), for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [hint, imageArea, pick, cancel])
        stack.axis = .vertical
        stack.spacing = 14
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -20),
            stack.topAnchor.constraint(equalTo: safe.topAnchor, constant: 16),
            stack.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -8),
            pick.heightAnchor.constraint(greaterThanOrEqualToConstant: 46),
            cancel.heightAnchor.constraint(greaterThanOrEqualToConstant: 44)
        ])
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        preview.frame = imageArea.bounds
        let angle: CGFloat
        switch view.window?.windowScene?.interfaceOrientation {
        case .landscapeLeft: angle = 0
        case .landscapeRight: angle = 180
        case .portraitUpsideDown: angle = 270
        default: angle = 90
        }
        if let connection = preview.connection, connection.isVideoRotationAngleSupported(angle) {
            connection.videoRotationAngle = angle
        }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        active = true
        start()
    }

    override func viewWillDisappear(_ animated: Bool) {
        active = false
        pause()
        super.viewWillDisappear(animated)
    }

    private func start() {
        guard active, !finished, !reading, presentedViewController == nil else { return }
        if !configured {
            guard let device = AVCaptureDevice.default(for: .video) else { return unavailable() }
            if AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined {
                Task { [weak self] in
                    _ = await AVCaptureDevice.requestAccess(for: .video)
                    self?.start()
                }
                return
            }
            let output = AVCaptureMetadataOutput()
            guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized,
                  let input = try? AVCaptureDeviceInput(device: device),
                  session.canAddInput(input) else { return unavailable() }
            session.addInput(input)
            guard session.canAddOutput(output) else { return unavailable() }
            session.addOutput(output)
            guard output.availableMetadataObjectTypes.contains(.qr) else { return unavailable() }
            output.metadataObjectTypes = [.qr]
            output.setMetadataObjectsDelegate(self, queue: .main)
            preview.session = session
            configured = true
            view.setNeedsLayout()
        }
        cameraQueue.async { [session] in
            if !session.isRunning { session.startRunning() }
        }
    }

    private func pause() {
        cameraQueue.async { [session] in
            if session.isRunning { session.stopRunning() }
        }
    }

    private func unavailable() {
        hint.text = "相机不可用，可从图片识别或返回粘贴链接。"
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput codes: [AVMetadataObject],
                        from connection: AVCaptureConnection) {
        guard active, !reading, codes.count == 1,
              let text = (codes.first as? AVMetadataMachineReadableCodeObject)?.stringValue else { return }
        finish(text)
    }

    @objc private func chooseImage() {
        guard !reading, !finished else { return }
        reading = true
        pick.isEnabled = false
        pause()
        var configuration = PHPickerConfiguration()
        configuration.selectionLimit = 1
        configuration.filter = .images
        let picker = PHPickerViewController(configuration: configuration)
        picker.delegate = self
        present(picker, animated: true)
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true) { [weak self] in
            guard let self, !self.finished else { return }
            guard let provider = results.first?.itemProvider else {
                self.reading = false
                self.pick.isEnabled = true
                self.start()
                return
            }
            self.hint.text = "正在本机识别二维码…"
            provider.loadFileRepresentation(forTypeIdentifier: UTType.image.identifier) { [weak self] url, _ in
                let value = url.flatMap(LinkImage.read)
                DispatchQueue.main.async {
                    guard let self, !self.finished else { return }
                    if let value { return self.finish(value) }
                    self.reading = false
                    self.pick.isEnabled = true
                    self.start()
                    self.hint.text = "未识别到单个二维码，请选择清晰、完整的图片。"
                }
            }
        }
    }

    @objc private func close() {
        finished = true
        dismiss(animated: true)
    }

    private func finish(_ value: String) {
        guard !finished else { return }
        finished = true
        dismiss(animated: true) { [onLink] in
            onLink?(value.utf8.count <= 2300 ? value : "")
        }
    }
}
