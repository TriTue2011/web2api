"""Phần thuần SSE dùng chung; thuật toán Python chuẩn để record và lùi.

Tách từ converter của ChatGPT/Gemini/Claude/Grok/Muse; không đọc mạng hoặc trạng thái.
Giữ thứ tự khóa và khoảng trắng JSON vì khách nhận bytes, không chỉ đối tượng JSON.
"""
import json


def dong_sse(du_lieu: str) -> bytes:
    return f"data: {du_lieu}\n\n".encode("utf-8")


def ma_hoa_sse(doi_tuong: dict) -> bytes:
    return dong_sse(json.dumps(doi_tuong, ensure_ascii=False))


def chunk_sse(model: str, ma_hoi: str, luc: int, delta: dict,
              ket_thuc: str | None = None) -> bytes:
    return ma_hoa_sse({
        "id": ma_hoi,
        "object": "chat.completion.chunk",
        "created": luc,
        "model": model,
        "choices": [{
            "index": 0,
            "delta": delta,
            "finish_reason": ket_thuc,
        }],
    })
