"""Phần thuần chat/SSE tách nguyên thuật toán từ tuyen; không I/O hay FastAPI."""
import json


def _index_hop_le(choice: dict) -> int | None:
    """`index` của một choice: thiếu → 0 (một choice); không phải số nguyên thật (list, dict, bool, chuỗi, số thực)
    → None: choice đó chuyển nguyên văn, không ném (giá trị lạ có thể không băm được)."""
    idx = choice.get("index", 0)
    return idx if isinstance(idx, int) and not isinstance(idx, bool) else None


def _co_tool_calls(choice: dict) -> bool:
    msg = choice.get("message") or choice.get("delta")
    return isinstance(msg, dict) and isinstance(msg.get("tool_calls"), list) and len(msg["tool_calls"]) > 0


def chuan_hoa_chat_thuong(noi_dung: bytes) -> bytes:
    """Phản hồi chat KHÔNG stream có tool_calls mà finish_reason là "stop" hoặc thiếu/null → "tool_calls" (SDK
    OpenAI/LangChain/n8n bỏ qua lời gọi hàm khi thấy "stop"). Thân không stream là trọn một lượt nên «thiếu» cũng là
    đã kết thúc. "length"/"content_filter" GIỮ NGUYÊN: lời gọi hàm bị cắt có tham số JSON đứt, gắn "tool_calls" là
    báo sai rằng nó hoàn chỉnh. Quyết bằng cấu trúc JSON; thân không phải JSON đúng dạng → nguyên văn."""
    try:
        j = json.loads(noi_dung)
    except (ValueError, RecursionError):
        return noi_dung
    choices = j.get("choices") if isinstance(j, dict) else None
    if not isinstance(choices, list):
        return noi_dung
    da_sua = False
    for choice in choices:
        if isinstance(choice, dict) and _co_tool_calls(choice) and choice.get("finish_reason") in ("stop", None):
            choice["finish_reason"] = "tool_calls"
            da_sua = True
    return json.dumps(j, ensure_ascii=False).encode("utf-8") if da_sua else noi_dung


def _chuan_hoa_khuc_stream(su_kien: bytes, choices_co_tool: set[int]) -> bytes:
    """Chuẩn hoá MỘT sự kiện SSE trọn vẹn: choice đã có tool_calls (ở sự kiện này hoặc trước đó, nhớ theo `index`
    trong `choices_co_tool`) mà kết thúc bằng finish_reason "stop" → "tool_calls". Trong stream, null nghĩa là CHƯA
    xong nên không đụng; "length"/"content_filter" giữ nguyên (xem _chuan_hoa_chat_thuong). Dòng nào không phải
    `data:` JSON đúng dạng → nguyên văn; dòng được ghi lại giữ nguyên ký tự cuối dòng (\r)."""
    if b"data:" not in su_kien:
        return su_kien
    da_sua_khuc = False
    dong_moi = []
    for dong in su_kien.split(b"\n"):
        than = dong.strip()
        j = None
        if than.startswith(b"data:") and than[5:].strip() != b"[DONE]":
            try:
                j = json.loads(than[5:])
            except (ValueError, RecursionError):
                j = None
        choices = j.get("choices") if isinstance(j, dict) else None
        da_sua_dong = False
        for choice in choices if isinstance(choices, list) else ():
            if not isinstance(choice, dict):
                continue
            idx = _index_hop_le(choice)
            if idx is None:
                continue
            if _co_tool_calls(choice):
                choices_co_tool.add(idx)
            if choice.get("finish_reason") == "stop" and idx in choices_co_tool:
                choice["finish_reason"] = "tool_calls"
                da_sua_dong = True
        if da_sua_dong:
            da_sua_khuc = True
            dong = b"data: " + json.dumps(j, ensure_ascii=False).encode("utf-8") + dong[len(dong.rstrip()):]
        dong_moi.append(dong)
    return b"\n".join(dong_moi) if da_sua_khuc else su_kien


def chuan_hoa_sse(su_kien: bytes, chi_so: list) -> dict:
    """Biên ghi/đối chiếu: quan sát cả bytes và trạng thái choice sau một sự kiện."""
    state = set(chi_so)
    body = _chuan_hoa_khuc_stream(su_kien, state)
    return {"body": body, "state": sorted(state)}
