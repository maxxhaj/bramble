import AppKit
import WebKit
// usage: render in.svg out.png size [bleed]  (bleed=1 draws the art full-square, no rounded plate)
let a = CommandLine.arguments
let url = URL(fileURLWithPath: a[1]); let out = a[2]; let size = Int(a[3])!
let svg = try! String(contentsOf: url)
let html = "<html><body style='margin:0;background:transparent'><div style='width:\(size)px;height:\(size)px'>\(svg.replacingOccurrences(of: "width=\"1024\" height=\"1024\"", with: "width=\"\(size)\" height=\"\(size)\""))</div></body></html>"
let app = NSApplication.shared
let cfg = WKWebViewConfiguration()
let wv = WKWebView(frame: NSRect(x: 0, y: 0, width: size, height: size), configuration: cfg)
wv.setValue(false, forKey: "drawsBackground")
class D: NSObject, WKNavigationDelegate {
  func webView(_ w: WKWebView, didFinish n: WKNavigation!) {
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
      let c = WKSnapshotConfiguration(); c.snapshotWidth = NSNumber(value: size)
      w.takeSnapshot(with: c) { img, err in
        guard let img = img, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff), let png = rep.representation(using: .png, properties: [:]) else { print("snapshot failed \(String(describing: err))"); exit(1) }
        try! png.write(to: URL(fileURLWithPath: out)); exit(0)
      }
    }
  }
}
let d = D(); wv.navigationDelegate = d
let win = NSWindow(contentRect: NSRect(x: 0, y: 0, width: size, height: size), styleMask: [.borderless], backing: .buffered, defer: false)
win.contentView = wv; win.orderBack(nil)
wv.loadHTMLString(html, baseURL: nil)
app.run()
