// Bộ xử lý tiếng trong AudioWorklet: gửi mẫu mic kênh đầu về luồng chính.
// Tệp riêng nạp bằng audioWorklet.addModule vì CSP cấm blob script.
class MicXuLy extends AudioWorkletProcessor {
  process(dauVao) {
    const kenh = dauVao[0] && dauVao[0][0];
    if (kenh && kenh.length) this.port.postMessage(Float32Array.from(kenh));
    return true;
  }
}

registerProcessor('mic-xu-ly', MicXuLy);
