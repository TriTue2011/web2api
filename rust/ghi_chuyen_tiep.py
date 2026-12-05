"""Ghi bằng chứng hành vi thực thi của ChuyenTiepOpenAI và BoDieuPhoiCombo (Đợt 6).

Chạy thuần ngoại tuyến với TransportGia + LuongByteGia và đồng hồ giả cố định
để tạo 4 tệp JSON xác định 100% trong rust/evidence/dot6/:
- chuyen_tiep_chat.json
- chuyen_tiep_nhi_phan.json
- combo_da_nguon.json
- tong_hop.json
"""

from __future__ import annotations

import asyncio
import hashlib
import json
import os
import re
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Callable

import httpx

ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from app.chuyen_tiep import ChuyenTiepOpenAI, LoiDichBiChan  # noqa: E402
from app.combo import (  # noqa: E402
    BoDieuPhoiCombo,
    bo_cau_chi,
    bo_dinh_phien,
    bo_han_muc,
)
from app.kho import che  # noqa: E402
from app.loi_openai import LoiOpenAI  # noqa: E402
from app.tuyen import _luong_sse_chuan_hoa  # noqa: E402

MOC_THOI_GIAN = 1700000000.0
K1 = "thu-nghiem-dot6-0001"
K2 = "thu-nghiem-dot6-0002"
K3 = "thu-nghiem-dot6-0003"
TAT_CA_KHOA_THO = (K1, K2, K3)
BASE_URL_GIA = "https://api.example.test/v1"
EVIDENCE_DIR = ROOT / "rust" / "evidence" / "dot6"


class LuongByteGia(httpx.AsyncByteStream):
    """Luồng byte giả thay thế socket mạng: hỗ trợ khúc byte, đứt giữa luồng, trễ và đếm aclose()."""

    def __init__(
        self,
        khuc_list: list[bytes],
        *,
        loi_sau_n: tuple[int, type[Exception], str] | None = None,
        tre_truoc: float = 0.0,
        tre_giua: float = 0.0,
    ) -> None:
        self.khuc_list = list(khuc_list)
        self.loi_sau_n = loi_sau_n
        self.tre_truoc = tre_truoc
        self.tre_giua = tre_giua
        self.da_aclose = False
        self.so_lan_aclose = 0
        self.so_khuc_da_phat = 0

    async def __aiter__(self):
        if self.tre_truoc > 0:
            await asyncio.sleep(self.tre_truoc)
        for idx, khuc in enumerate(self.khuc_list):
            if self.loi_sau_n is not None and idx == self.loi_sau_n[0]:
                _, exc_cls, msg = self.loi_sau_n
                raise exc_cls(msg)
            if idx > 0 and self.tre_giua > 0:
                await asyncio.sleep(self.tre_giua)
            self.so_khuc_da_phat += 1
            yield khuc
        if self.loi_sau_n is not None and len(self.khuc_list) == self.loi_sau_n[0]:
            _, exc_cls, msg = self.loi_sau_n
            raise exc_cls(msg)

    async def aclose(self) -> None:
        self.da_aclose = True
        self.so_lan_aclose += 1


def _che_gia_tri(van_ban: str) -> str:
    ra = str(van_ban)
    for k in TAT_CA_KHOA_THO:
        ra = ra.replace(k, che(k))
    return ra


def _tao_spec_phan_hoi(spec: dict[str, Any], raw_key: str, request: httpx.Request) -> tuple[httpx.Response, LuongByteGia]:
    loai = spec["loai"]
    if loai == "timeout_send":
        raise httpx.ReadTimeout("timeout_send", request=request)
    if loai == "connect_error":
        raise httpx.ConnectError("connect_error", request=request)
    if loai == "ssrf_blocked":
        raise LoiDichBiChan("ssrf_blocked", request=request)

    if loai == "200_json":
        payload = spec.get(
            "body",
            {
                "id": "chatcmpl-gia",
                "object": "chat.completion",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": spec.get("content", "ok")}, "finish_reason": "stop"}],
            },
        )
        khuc = [json.dumps(payload, ensure_ascii=False).encode("utf-8")]
        headers = {"content-type": "application/json", **dict(spec.get("headers") or {})}
        luong = LuongByteGia(khuc)
        return httpx.Response(200, headers=headers, stream=luong), luong

    if loai == "200_sse":
        khuc = list(
            spec.get(
                "chunks",
                [
                    b'data: {"choices":[{"index":0,"delta":{"content":"xin "}}]}\n\n',
                    b'data: {"choices":[{"index":0,"delta":{"content":"chao"},"finish_reason":"stop"}]}\n\n',
                    b"data: [DONE]\n\n",
                ],
            )
        )
        headers = {"content-type": "text/event-stream", **dict(spec.get("headers") or {})}
        luong = LuongByteGia(
            khuc,
            tre_truoc=float(spec.get("tre_truoc", 0.0)),
            tre_giua=float(spec.get("tre_giua", 0.0)),
        )
        return httpx.Response(200, headers=headers, stream=luong), luong

    if loai == "200_nhi_phan":
        khuc = list(spec.get("chunks", [bytes(range(256))]))
        headers = {"content-type": spec.get("content_type", "audio/mpeg"), **dict(spec.get("headers") or {})}
        luong = LuongByteGia(
            khuc,
            tre_truoc=float(spec.get("tre_truoc", 0.0)),
            tre_giua=float(spec.get("tre_giua", 0.0)),
        )
        return httpx.Response(200, headers=headers, stream=luong), luong

    if loai == "dut_sau_byte_dau_sse":
        khuc = list(
            spec.get(
                "chunks",
                [
                    b'data: {"choices":[{"index":0,"delta":{"content":"bat-dau"}}]}\n\n',
                    b'data: {"choices":[{"index":0,"delta":{"content":"khong-toi"}}]}\n\n',
                ],
            )
        )
        exc_cls = spec.get("exc_cls", httpx.RemoteProtocolError)
        luong = LuongByteGia(khuc, loi_sau_n=(1, exc_cls, "stream dropped after first event"))
        return httpx.Response(200, headers={"content-type": "text/event-stream"}, stream=luong), luong

    if loai == "dut_sau_byte_dau_nhi_phan":
        khuc = list(spec.get("chunks", [bytes(range(128)), bytes(range(128, 256))]))
        exc_cls = spec.get("exc_cls", httpx.RemoteProtocolError)
        luong = LuongByteGia(khuc, loi_sau_n=(1, exc_cls, "binary stream dropped"))
        return httpx.Response(200, headers={"content-type": "audio/mpeg"}, stream=luong), luong

    if loai == "cham_doc_than":
        khuc = [b'{"choices":[{"index":0,"message":{"role":"assistant","content":"tre"}}]}']
        luong = LuongByteGia(khuc, tre_truoc=float(spec.get("tre_truoc", 0.2)))
        return httpx.Response(200, headers={"content-type": "application/json"}, stream=luong), luong

    if loai == "qua_lon":
        so_byte = int(spec.get("so_byte", 2048))
        khuc = [b"x" * (so_byte // 2), b"x" * (so_byte - so_byte // 2)]
        luong = LuongByteGia(khuc)
        return httpx.Response(200, headers={"content-type": "application/json"}, stream=luong), luong

    if loai == "400_mang":
        msg = spec.get("message", f"API key not valid: {raw_key}")
        body = json.dumps([{"error": {"code": 400, "status": "INVALID_ARGUMENT", "message": msg}}], ensure_ascii=False).encode("utf-8")
        luong = LuongByteGia([body])
        return httpx.Response(400, headers={"content-type": "application/json"}, stream=luong), luong

    if loai == "400_dict":
        msg = spec.get("message", "Invalid request payload")
        body = json.dumps({"error": {"message": msg, "type": "invalid_request_error", "code": 400}}, ensure_ascii=False).encode("utf-8")
        luong = LuongByteGia([body])
        return httpx.Response(400, headers={"content-type": "application/json"}, stream=luong), luong

    if loai == "404_model":
        msg = spec.get("message", "Model not found for this project")
        body = json.dumps({"error": {"message": msg, "type": "not_found_error", "code": "model_not_found"}}, ensure_ascii=False).encode("utf-8")
        luong = LuongByteGia([body])
        return httpx.Response(404, headers={"content-type": "application/json"}, stream=luong), luong

    if loai == "429":
        headers = {"content-type": "application/json"}
        if spec.get("retry_after") is not None:
            headers["retry-after"] = str(spec["retry_after"])
        body = json.dumps({"error": {"message": "Rate limit exceeded", "type": "rate_limit_error", "code": "rate_limit_exceeded"}}, ensure_ascii=False).encode("utf-8")
        luong = LuongByteGia([body])
        return httpx.Response(429, headers=headers, stream=luong), luong

    if loai in ("401", "403", "500", "502", "503"):
        ma = int(loai)
        msg = spec.get("message", f"Upstream error {ma} for {raw_key}" if ma in (401, 403) else f"Server error {ma}")
        body = json.dumps({"error": {"message": msg, "code": ma}}, ensure_ascii=False).encode("utf-8")
        luong = LuongByteGia([body])
        return httpx.Response(ma, headers={"content-type": "application/json"}, stream=luong), luong

    raise ValueError(f"Kịch bản TransportGia chưa hỗ trợ: {loai}")


class TransportGia(httpx.AsyncBaseTransport):
    """Transport giả ghi nhật ký mọi lượt gọi với khoá đã che, không mở socket thật."""

    def __init__(self, bang_kich_ban: dict[str, list[dict[str, Any]]] | Callable[[str, Any, str, int], dict[str, Any]]) -> None:
        self.bang_kich_ban = bang_kich_ban
        self._chi_so_theo_khoa: dict[str, int] = {}
        self.nhat_ky: list[dict[str, Any]] = []
        self._luong_list: list[LuongByteGia | None] = []
        self.luot_tong = 0

    def _chon_spec(self, raw_key: str, model: Any, endpoint: str) -> dict[str, Any]:
        if callable(self.bang_kich_ban):
            return self.bang_kich_ban(raw_key, model, endpoint, self.luot_tong)
        ds = self.bang_kich_ban.get(raw_key)
        if ds is None:
            ds = self.bang_kich_ban.get("*")
        if not ds:
            return {"loai": "200_json"}
        idx = self._chi_so_theo_khoa.get(raw_key, 0)
        self._chi_so_theo_khoa[raw_key] = idx + 1
        return ds[idx] if idx < len(ds) else ds[-1]

    async def handle_async_request(self, request: httpx.Request) -> httpx.Response:
        self.luot_tong += 1
        auth = request.headers.get("authorization", "")
        raw_key = auth[7:] if auth.startswith("Bearer ") else ""
        khoa_che = che(raw_key) if raw_key else "(khong_khoa)"

        ct_hdr = request.headers.get("content-type", "")
        model = None
        if "application/json" in ct_hdr and request.content:
            try:
                model = json.loads(request.content).get("model")
            except (ValueError, AttributeError):
                model = None

        headers_quan_trong: dict[str, str] = {}
        if auth:
            headers_quan_trong["authorization"] = f"Bearer {khoa_che}"
        if ct_hdr:
            headers_quan_trong["content-type"] = ct_hdr
        for k, v in request.headers.items():
            kl = k.lower()
            if kl.startswith("x-") and kl != "x-forwarded-for":
                headers_quan_trong[kl] = _che_gia_tri(v)

        spec = self._chon_spec(raw_key, model, request.url.path)
        muc_log: dict[str, Any] = {
            "luot": self.luot_tong,
            "khoa": khoa_che,
            "model": model,
            "endpoint": request.url.path,
            "headers_quan_trong": headers_quan_trong,
            "ket_qua_upstream": spec["loai"],
        }
        self.nhat_ky.append(muc_log)
        try:
            resp, luong = _tao_spec_phan_hoi(spec, raw_key, request)
        except Exception:
            self._luong_list.append(None)
            muc_log["aclose"] = None
            raise
        self._luong_list.append(luong)
        return resp

    def dong_bo_aclose(self) -> list[bool | None]:
        ket_qua: list[bool | None] = []
        for muc, luong in zip(self.nhat_ky, self._luong_list):
            if luong is None:
                muc["aclose"] = None
                ket_qua.append(None)
            else:
                muc["aclose"] = luong.da_aclose
                muc["so_lan_aclose"] = luong.so_lan_aclose
                ket_qua.append(luong.da_aclose)
        return ket_qua


def _tao_chuyen_tiep(
    khoa_list: list[str],
    transport: TransportGia,
    dong_ho: list[float],
    *,
    tien_to: str = "gia",
    ten: str = "DichVuGia",
    phan_loai_loi: Callable[[int, dict, dict], str | None] | None = None,
    kha_nang: tuple[str, ...] = ("noi",),
) -> ChuyenTiepOpenAI:
    ct = ChuyenTiepOpenAI(
        ten=ten,
        tien_to=tien_to,
        base_url=BASE_URL_GIA,
        khoa=khoa_list,
        phan_loai_loi=phan_loai_loi,
        kha_nang=kha_nang,
    )
    ct._khach = httpx.AsyncClient(transport=transport, follow_redirects=False)
    ct._dong_ho = lambda: dong_ho[0]
    return ct


def _tom_tat_danh_dau_ct(ct: ChuyenTiepOpenAI) -> dict[str, Any]:
    dem_che: dict[str, Any] = {}
    for k, v in ct._dem.items():
        dem_che[che(k)] = {
            "luot": dict(v.get("luot", {})),
            "so_429": v.get("so_429", 0),
            "dung_cuoi": v.get("dung_cuoi"),
            "lan_429_cuoi": v.get("lan_429_cuoi"),
        }
    kn_che: dict[str, Any] = {}
    for (k, kn), v in sorted(ct._kn.items(), key=lambda x: (che(x[0][0]), x[0][1])):
        kn_che[f"{che(k)}|{kn}"] = {
            "dung_duoc": bool(v.get("dung_duoc")),
            "ma": v.get("ma"),
            "den": v.get("den"),
        }
    return {
        "_nghi": {che(k): v for k, v in ct._nghi.items()},
        "_nghi_ma": {che(k): v for k, v in ct._nghi_ma.items()},
        "_chat_duoc": sorted(che(k) for k in ct._chat_duoc),
        "_khong_co": {f"{che(k)}|{m}": v for (k, m), v in ct._khong_co.items()},
        "_model_duoc": [[che(k), m] for k, m in ct._model_duoc.keys()],
        "_kn": kn_che,
        "_dang_dung": che(ct._dang_dung) if ct._dang_dung else None,
        "_dem": dem_che,
    }


def _tom_tat_body_json(raw: bytes) -> dict[str, Any] | str:
    try:
        j = json.loads(raw)
    except ValueError:
        return raw.decode("utf-8", errors="replace")[:200]
    if isinstance(j, dict) and "error" in j:
        return {"error": j["error"]}
    if isinstance(j, dict):
        tom_tat: dict[str, Any] = {}
        for k in ("id", "object"):
            if k in j:
                tom_tat[k] = j[k]
        if "choices" in j and isinstance(j["choices"], list) and j["choices"]:
            c0 = j["choices"][0]
            if isinstance(c0, dict):
                tom_tat["choice0"] = c0
        return tom_tat or j
    return str(j)[:200]


def _code_tu_ket_qua(ma: int, raw: bytes | None) -> Any:
    if ma < 400 or raw is None:
        return None
    try:
        j = json.loads(raw)
        if isinstance(j, list) and j and isinstance(j[0], dict):
            j = j[0]
        if isinstance(j, dict) and isinstance(j.get("error"), dict):
            return j["error"].get("code")
    except ValueError:
        pass
    return None


def _chuan_hoa_headers(headers: dict[str, str]) -> dict[str, str]:
    ra: dict[str, str] = {}
    for k, v in sorted(dict(headers or {}).items(), key=lambda x: x[0].lower()):
        kl = k.lower()
        val = str(v)
        if kl == "x-web2api-duong":
            val = re.sub(r" \(\d+ms\)", " (<tre>ms)", val)
        ra[kl] = _che_gia_tri(val)
    return ra


async def _thu_stream_sse(it, *, giu_giay: float = 15.0) -> list[str]:
    chuan = _luong_sse_chuan_hoa(it, giu_giay=giu_giay, dem_toi_da=1024 * 1024)
    khuc_ra: list[str] = []
    async for khuc in chuan:
        khuc_ra.append(khuc.decode("utf-8", errors="replace"))
    return khuc_ra


def _reset_combo_state() -> None:
    bo_cau_chi._states.clear()
    bo_han_muc._nghi.clear()
    bo_dinh_phien._map.clear()


class _EnvTam:
    """Đặt và khôi phục biến môi trường an toàn."""

    def __init__(self, cap_nhat: dict[str, str | None]) -> None:
        self.cap_nhat = cap_nhat
        self.cu: dict[str, str | None] = {}

    def __enter__(self):
        for k, v in self.cap_nhat.items():
            self.cu[k] = os.environ.get(k)
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        return self

    def __exit__(self, exc_type, exc, tb):
        for k, old in self.cu.items():
            if old is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = old


# ───────────── 1. CHUYEN TIEP CHAT ─────────────

async def _ghi_chuyen_tiep_chat() -> dict[str, Any]:
    ca: list[dict[str, Any]] = []
    khoa_theo_so = {1: [K1], 2: [K1, K2], 3: [K1, K2, K3]}

    async def chay_ca(
        cid: str,
        nhom: str,
        so_khoa: int,
        bang: dict[str, list[dict[str, Any]]],
        doi_luc_nao: str,
        fn,
        *,
        phan_loai_loi=None,
    ) -> None:
        dong_ho = [MOC_THOI_GIAN]
        tr = TransportGia(bang)
        ct = _tao_chuyen_tiep(khoa_theo_so[so_khoa], tr, dong_ho, phan_loai_loi=phan_loai_loi)
        try:
            ket_qua = await fn(ct, tr, dong_ho)
        finally:
            await ct.dung()
        aclose_list = tr.dong_bo_aclose()
        ca.append(
            {
                "id": cid,
                "nhom": nhom,
                "so_khoa": so_khoa,
                "thu_tu_thu": tr.nhat_ky,
                "doi_luc_nao": doi_luc_nao,
                "ket_qua_khach": ket_qua,
                "danh_dau": _tom_tat_danh_dau_ct(ct),
                "aclose": aclose_list,
            }
        )

    def body_m(m: str = "gia/m1", stream: bool = False) -> dict[str, Any]:
        return {"model": m, "messages": [{"role": "user", "content": "xin chao"}], "stream": stream}

    # 1) 200_thuong (1/2/3 khoa)
    for sk in (1, 2, 3):
        bang = {k: [{"loai": "200_json", "headers": {"set-cookie": "s=1", "server": "ngin-gia"}, "content": f"chao-{i}"}] for i, k in enumerate(khoa_theo_so[sk], 1)}

        async def _fn_200(ct: ChuyenTiepOpenAI, _tr, _dh, n_turns=sk):
            cac_luot = []
            ma, hd, raw = 0, {}, b""
            for _ in range(n_turns):
                ma, hd, raw = await ct.chat(body_m(), stream=False)
                cac_luot.append({"status": ma, "headers": _chuan_hoa_headers(hd), "body_tom_tat": _tom_tat_body_json(raw)})
            return {"status": ma, "headers": _chuan_hoa_headers(hd), "code": None, "body_tom_tat": _tom_tat_body_json(raw), "cac_luot": cac_luot}

        await chay_ca(
            f"chat_200_thuong_{sk}k",
            "200_thuong",
            sk,
            bang,
            "khong_doi_xoay_vong_round_robin" if sk > 1 else "khong_doi",
            _fn_200,
        )

    # 2) 200_stream (1/2/3 khoa, qua _luong_sse_chuan_hoa)
    chunks_tool_tach = [
        b'data: {"choices":[{"index":0,"delta":',
        b'{"tool_calls":[{"index":0,"id":"c1","function":{"name":"f"}}]},"finish_reason":"stop"}]}\n\n',
        b"data: [DONE]\n\n",
    ]
    await chay_ca(
        "chat_200_stream_1k",
        "200_stream",
        1,
        {K1: [{"loai": "200_sse", "chunks": chunks_tool_tach}]},
        "khong_doi",
        lambda ct, _t, _d: _chay_stream_chat(ct, body_m(stream=True)),
    )
    await chay_ca(
        "chat_200_stream_2k",
        "200_stream",
        2,
        {
            K1: [{"loai": "429", "retry_after": "20"}],
            K2: [{"loai": "200_sse", "tre_giua": 0.06}],
        },
        "truoc_byte_dau_khi_K1_429",
        lambda ct, _t, _d: _chay_stream_chat(ct, body_m(stream=True), giu_giay=0.025),
    )
    await chay_ca(
        "chat_200_stream_3k",
        "200_stream",
        3,
        {
            K1: [{"loai": "429"}],
            K2: [{"loai": "401"}],
            K3: [{"loai": "200_sse", "chunks": chunks_tool_tach}],
        },
        "truoc_byte_dau_khi_K1_429_K2_401",
        lambda ct, _t, _d: _chay_stream_chat(ct, body_m(stream=True)),
    )

    # 3) 400_khoa_sai (1/2/3 khoa)
    await chay_ca(
        "chat_400_khoa_sai_1k_mang",
        "400_khoa_sai",
        1,
        {K1: [{"loai": "400_mang"}]},
        "khong_doi_chi_1_khoa_tra_400",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_400_khoa_sai_2k_phan_xu_200",
        "400_khoa_sai",
        2,
        {K1: [{"loai": "400_mang"}], K2: [{"loai": "200_json"}]},
        "truoc_byte_dau_khi_K1_400_chua_ro_K2_200_danh_dau_K1",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_400_khoa_sai_2k_ca_hai_400",
        "400_khoa_sai",
        2,
        {K1: [{"loai": "400_dict"}], K2: [{"loai": "400_dict"}]},
        "thu_ca_2_deu_400_khong_danh_dau",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )

    async def _fn_400_da_chat_duoc(ct: ChuyenTiepOpenAI, _tr, _dh):
        # Luot 1: K1 -> 200 (K1 vao _chat_duoc); Luot 2: K2 -> 200; Luot 3: K1 -> 400 -> tra ngay khong thu K2
        await ct.chat(body_m(), stream=False)
        await ct.chat(body_m(), stream=False)
        return await _chay_thuong_chat(ct, body_m())

    await chay_ca(
        "chat_400_khoa_sai_2k_da_chat_duoc",
        "400_khoa_sai",
        2,
        {K1: [{"loai": "200_json"}, {"loai": "400_dict"}], K2: [{"loai": "200_json"}]},
        "khong_doi_vi_K1_da_chat_duoc_xoa_khoi_chat_duoc",
        _fn_400_da_chat_duoc,
    )
    await chay_ca(
        "chat_400_khoa_sai_3k_phan_xu_200",
        "400_khoa_sai",
        3,
        {K1: [{"loai": "400_mang"}], K2: [{"loai": "400_dict"}], K3: [{"loai": "200_json"}]},
        "truoc_byte_dau_K1_K2_400_K3_200_danh_dau_K1_K2",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_400_khoa_sai_3k_tat_ca_400",
        "400_khoa_sai",
        3,
        {K1: [{"loai": "400_dict"}], K2: [{"loai": "400_dict"}], K3: [{"loai": "400_dict"}]},
        "thu_ca_3_deu_400_khong_danh_dau",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )

    # 4) 404_model (1/2/3 khoa)
    await chay_ca(
        "chat_404_model_1k",
        "404_model",
        1,
        {K1: [{"loai": "404_model"}]},
        "khong_doi_chi_1_khoa_tra_404",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m("gia/m-cu")),
    )

    async def _fn_404_2k_phan_xu(ct: ChuyenTiepOpenAI, _tr, _dh):
        r1 = await _chay_thuong_chat(ct, body_m("gia/m-cu"))
        r2 = await _chay_thuong_chat(ct, body_m("gia/m-cu"))
        return {"luot_1": r1, "luot_2_bo_qua_K1": r2, "status": r2["status"], "headers": r2["headers"], "code": r2["code"], "body_tom_tat": r2["body_tom_tat"]}

    await chay_ca(
        "chat_404_model_2k_phan_xu_200",
        "404_model",
        2,
        {K1: [{"loai": "404_model"}], K2: [{"loai": "200_json"}, {"loai": "200_json"}]},
        "luot_1_doi_K1_404_sang_K2_200_ghi_khong_co_luot_2_bo_qua_K1",
        _fn_404_2k_phan_xu,
    )
    await chay_ca(
        "chat_404_model_2k_ca_hai_404",
        "404_model",
        2,
        {K1: [{"loai": "404_model"}], K2: [{"loai": "404_model"}]},
        "thu_ca_2_deu_404_khong_ghi_so",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m("gia/m-khong-co")),
    )
    await chay_ca(
        "chat_404_model_3k_phan_xu_200",
        "404_model",
        3,
        {K1: [{"loai": "404_model"}], K2: [{"loai": "404_model"}], K3: [{"loai": "200_json"}]},
        "doi_K1_K2_404_sang_K3_200_ghi_so_K1_K2",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m("gia/m-cu")),
    )
    await chay_ca(
        "chat_404_model_3k_tat_ca_404",
        "404_model",
        3,
        {K1: [{"loai": "404_model"}], K2: [{"loai": "404_model"}], K3: [{"loai": "404_model"}]},
        "thu_ca_3_deu_404_khong_ghi_so",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m("gia/m-khong-co")),
    )

    # 5) 429_han_muc (1/2/3 khoa)
    async def _fn_429_1k(ct: ChuyenTiepOpenAI, _tr, _dh):
        r1 = await _chay_thuong_chat(ct, body_m())
        r2 = await _chay_thuong_chat(ct, body_m())  # khoa dang nghi -> chan cuc bo khong goi upstream
        return {"luot_1": r1, "luot_2_cuc_bo": r2, "status": r2["status"], "headers": r2["headers"], "code": r2["code"], "body_tom_tat": r2["body_tom_tat"]}

    await chay_ca(
        "chat_429_han_muc_1k",
        "429_han_muc",
        1,
        {K1: [{"loai": "429", "retry_after": "15"}]},
        "khong_doi_ghi_nghi_15s_luot_2_tu_choi_cuc_bo",
        _fn_429_1k,
    )
    await chay_ca(
        "chat_429_han_muc_2k",
        "429_han_muc",
        2,
        {K1: [{"loai": "429"}], K2: [{"loai": "200_json"}]},
        "doi_K1_429_nghi_60s_sang_K2_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_429_han_muc_3k",
        "429_han_muc",
        3,
        {K1: [{"loai": "429", "retry_after": "30"}], K2: [{"loai": "429", "retry_after": "1200"}], K3: [{"loai": "200_json"}]},
        "doi_K1_429_30s_K2_429_tran_600s_sang_K3_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_429_han_muc_3k_het_sach",
        "429_han_muc",
        3,
        {K1: [{"loai": "429", "retry_after": "20"}], K2: [{"loai": "429", "retry_after": "45"}], K3: [{"loai": "429", "retry_after": "30"}]},
        "thu_het_3_khoa_429_retry_after_min_20s",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )

    # 6) 401_403_khoa_hong (1/2/3 khoa + chan_vung)
    await chay_ca(
        "chat_401_403_1k",
        "401_403_khoa_hong",
        1,
        {K1: [{"loai": "401"}]},
        "khong_doi_nghi_3600s_che_khoa_trong_thong_diep",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_401_403_2k",
        "401_403_khoa_hong",
        2,
        {K1: [{"loai": "403"}], K2: [{"loai": "200_json"}]},
        "doi_K1_403_nghi_3600s_sang_K2_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_401_403_3k",
        "401_403_khoa_hong",
        3,
        {K1: [{"loai": "401"}], K2: [{"loai": "403"}], K3: [{"loai": "200_json"}]},
        "doi_K1_401_K2_403_sang_K3_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_401_403_3k_chan_vung",
        "401_403_khoa_hong",
        3,
        {K1: [{"loai": "403"}], K2: [{"loai": "200_json"}], K3: [{"loai": "200_json"}]},
        "khong_doi_chan_vung_tra_ngay_khong_danh_dau",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
        phan_loai_loi=lambda ma, _l, _b: "chan_vung" if ma == 403 else None,
    )

    # 7) 5xx_va_mang (1/2/3 khoa + qua_lon)
    await chay_ca(
        "chat_5xx_va_mang_1k",
        "5xx_va_mang",
        1,
        {K1: [{"loai": "503"}]},
        "khong_doi_chi_1_khoa_tra_503",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_5xx_va_mang_2k_502",
        "5xx_va_mang",
        2,
        {K1: [{"loai": "502"}], K2: [{"loai": "200_json"}]},
        "doi_them_1_khoa_khi_K1_502_sang_K2_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_5xx_va_mang_2k_connect_error",
        "5xx_va_mang",
        2,
        {K1: [{"loai": "connect_error"}], K2: [{"loai": "200_json"}]},
        "doi_them_1_khoa_khi_K1_connect_error_sang_K2_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_5xx_va_mang_3k_chi_thu_them_1",
        "5xx_va_mang",
        3,
        {K1: [{"loai": "500"}], K2: [{"loai": "503"}], K3: [{"loai": "200_json"}]},
        "chi_thu_them_dung_1_khoa_dung_sau_K2_khong_goi_K3",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    with _EnvTam({"WEB2API_PHAN_HOI_TOI_DA_MB": "0.001"}):
        await chay_ca(
            "chat_5xx_va_mang_1k_qua_lon",
            "5xx_va_mang",
            1,
            {K1: [{"loai": "qua_lon", "so_byte": 2048}]},
            "khong_doi_qua_tran_2048B_tra_502_upstream_too_large",
            lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
        )

    # 8) dut_giua_luong (1/2/3 khoa)
    await chay_ca(
        "chat_dut_giua_luong_1k",
        "dut_giua_luong",
        1,
        {K1: [{"loai": "dut_sau_byte_dau_sse", "exc_cls": httpx.RemoteProtocolError}]},
        "khong_doi_phat_sse_stream_interrupted",
        lambda ct, _t, _d: _chay_stream_chat(ct, body_m(stream=True)),
    )
    await chay_ca(
        "chat_dut_giua_luong_2k",
        "dut_giua_luong",
        2,
        {K1: [{"loai": "dut_sau_byte_dau_sse", "exc_cls": httpx.ReadError}], K2: [{"loai": "200_sse"}]},
        "khong_doi_sau_byte_dau_khong_thu_K2",
        lambda ct, _t, _d: _chay_stream_chat(ct, body_m(stream=True)),
    )
    await chay_ca(
        "chat_dut_giua_luong_3k",
        "dut_giua_luong",
        3,
        {
            K1: [{"loai": "429"}],
            K2: [{"loai": "dut_sau_byte_dau_sse", "exc_cls": httpx.RemoteProtocolError}],
            K3: [{"loai": "200_sse"}],
        },
        "doi_truoc_byte_dau_K1_429_sang_K2_sau_byte_dau_dut_khong_doi_K3",
        lambda ct, _t, _d: _chay_stream_chat(ct, body_m(stream=True)),
    )

    # 9) cham_timeout (1/2/3 khoa + cham_doc_than)
    await chay_ca(
        "chat_cham_timeout_1k_send",
        "cham_timeout",
        1,
        {K1: [{"loai": "timeout_send"}]},
        "khong_doi_tra_504_timeout",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_cham_timeout_2k_send",
        "cham_timeout",
        2,
        {K1: [{"loai": "timeout_send"}], K2: [{"loai": "200_json"}]},
        "doi_them_1_khoa_khi_K1_timeout_sang_K2_200",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    await chay_ca(
        "chat_cham_timeout_3k_send",
        "cham_timeout",
        3,
        {K1: [{"loai": "timeout_send"}], K2: [{"loai": "timeout_send"}], K3: [{"loai": "200_json"}]},
        "chi_thu_them_1_khoa_dung_sau_K2_khong_goi_K3",
        lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
    )
    with _EnvTam({"WEB2API_PHAN_HOI_TOI_DA_GIAY": "0.05"}):
        await chay_ca(
            "chat_cham_timeout_1k_doc_than",
            "cham_timeout",
            1,
            {K1: [{"loai": "cham_doc_than", "tre_truoc": 0.2}]},
            "khong_doi_qua_tran_doc_than_tra_504_upstream_timeout",
            lambda ct, _t, _d: _chay_thuong_chat(ct, body_m()),
        )

    # 10) khach_huy (1/2/3 khoa)
    await chay_ca(
        "chat_khach_huy_1k_truoc_byte_dau",
        "khach_huy",
        1,
        {K1: [{"loai": "200_sse", "tre_truoc": 0.5}]},
        "khong_doi_khach_huy_truoc_byte_dau_dong_upstream",
        lambda ct, _t, _d: _chay_huy_stream_chat(ct, body_m(stream=True), sau_bao_nhieu_khuc=0),
    )
    await chay_ca(
        "chat_khach_huy_2k_sau_byte_dau",
        "khach_huy",
        2,
        {K1: [{"loai": "200_sse", "tre_giua": 0.5}], K2: [{"loai": "200_sse"}]},
        "khong_doi_khach_huy_sau_byte_dau_khong_thu_K2",
        lambda ct, _t, _d: _chay_huy_stream_chat(ct, body_m(stream=True), sau_bao_nhieu_khuc=1),
    )
    await chay_ca(
        "chat_khach_huy_3k_sau_chuyen_khoa",
        "khach_huy",
        3,
        {K1: [{"loai": "429"}], K2: [{"loai": "200_sse", "tre_giua": 0.5}], K3: [{"loai": "200_sse"}]},
        "doi_K1_429_sang_K2_khach_huy_sau_byte_dau_khong_thu_K3",
        lambda ct, _t, _d: _chay_huy_stream_chat(ct, body_m(stream=True), sau_bao_nhieu_khuc=1),
    )

    return {"moc_thoi_gian": MOC_THOI_GIAN, "tong_so_ca": len(ca), "ca": ca}


async def _chay_thuong_chat(ct: ChuyenTiepOpenAI, body: dict[str, Any]) -> dict[str, Any]:
    ma, hd, raw = await ct.chat(body, stream=False)
    return {
        "status": ma,
        "headers": _chuan_hoa_headers(hd),
        "code": _code_tu_ket_qua(ma, raw),
        "body_tom_tat": _tom_tat_body_json(raw),
    }


async def _chay_stream_chat(ct: ChuyenTiepOpenAI, body: dict[str, Any], *, giu_giay: float = 15.0) -> dict[str, Any]:
    ma, hd, noi_dung = await ct.chat(body, stream=True)
    if isinstance(noi_dung, bytes):
        return {
            "status": ma,
            "headers": _chuan_hoa_headers(hd),
            "code": _code_tu_ket_qua(ma, noi_dung),
            "body_tom_tat": _tom_tat_body_json(noi_dung),
        }
    khuc_sse = await _thu_stream_sse(noi_dung, giu_giay=giu_giay)
    return {
        "status": ma,
        "headers": _chuan_hoa_headers(hd),
        "code": None,
        "cac_khuc_sse": khuc_sse,
    }


async def _chay_huy_stream_chat(ct: ChuyenTiepOpenAI, body: dict[str, Any], *, sau_bao_nhieu_khuc: int) -> dict[str, Any]:
    ma, hd, noi_dung = await ct.chat(body, stream=True)
    chuan = _luong_sse_chuan_hoa(noi_dung, giu_giay=15.0, dem_toi_da=1024 * 1024)
    da_nhan: list[str] = []
    bi_huy = False
    task: asyncio.Task | None = None

    async def tieu_thu():
        async for khuc in chuan:
            da_nhan.append(khuc.decode("utf-8", errors="replace"))
            if sau_bao_nhieu_khuc > 0 and len(da_nhan) >= sau_bao_nhieu_khuc and task is not None:
                asyncio.get_running_loop().call_later(0.02, task.cancel)

    task = asyncio.create_task(tieu_thu())
    if sau_bao_nhieu_khuc == 0:
        await asyncio.sleep(0.02)
        task.cancel()
    try:
        await task
    except asyncio.CancelledError:
        bi_huy = True
    return {
        "status": ma,
        "headers": _chuan_hoa_headers(hd),
        "code": "cancelled",
        "da_huy": bi_huy,
        "cac_khuc_sse_truoc_huy": da_nhan,
    }


# ───────────── 2. CHUYEN TIEP NHI PHAN ─────────────

async def _ghi_chuyen_tiep_nhi_phan() -> dict[str, Any]:
    ca: list[dict[str, Any]] = []
    khoa_theo_so = {1: [K1], 2: [K1, K2], 3: [K1, K2, K3]}

    async def chay_ca(
        cid: str,
        nhom: str,
        so_khoa: int,
        bang: dict[str, list[dict[str, Any]]],
        doi_luc_nao: str,
        fn,
    ) -> None:
        dong_ho = [MOC_THOI_GIAN]
        tr = TransportGia(bang)
        ct = _tao_chuyen_tiep(khoa_theo_so[so_khoa], tr, dong_ho, kha_nang=("noi",))
        try:
            ket_qua = await fn(ct, tr, dong_ho)
        finally:
            await ct.dung()
        aclose_list = tr.dong_bo_aclose()
        ca.append(
            {
                "id": cid,
                "nhom": nhom,
                "so_khoa": so_khoa,
                "thu_tu_thu": tr.nhat_ky,
                "doi_luc_nao": doi_luc_nao,
                "ket_qua_khach": ket_qua,
                "danh_dau": _tom_tat_danh_dau_ct(ct),
                "aclose": aclose_list,
            }
        )

    du_lieu_256 = bytes(range(256)) * 4
    cac_khuc_256 = [du_lieu_256[i : i + 256] for i in range(0, len(du_lieu_256), 256)]
    sha_chuan = hashlib.sha256(du_lieu_256).hexdigest()

    def body_noi() -> dict[str, Any]:
        return {"model": "gia/tts-1", "input": "xin chao", "voice": "alloy"}

    async def doc_nhi_phan_200(ct: ChuyenTiepOpenAI) -> dict[str, Any]:
        ma, hd, noi_dung = await ct.noi(body_noi())
        if isinstance(noi_dung, bytes):
            return {"status": ma, "headers": _chuan_hoa_headers(hd), "code": _code_tu_ket_qua(ma, noi_dung), "body_tom_tat": _tom_tat_body_json(noi_dung)}
        dem = bytearray()
        async for khuc in noi_dung:
            dem.extend(khuc)
        raw = bytes(dem)
        return {
            "status": ma,
            "headers": _chuan_hoa_headers(hd),
            "code": None,
            "so_byte": len(raw),
            "so_gia_tri_byte_duy_nhat": len(set(raw)),
            "sha256": hashlib.sha256(raw).hexdigest(),
            "khop_sha256_chuan": hashlib.sha256(raw).hexdigest() == sha_chuan,
        }

    # 1) nhi_phan_200 (1/2/3 khoa)
    await chay_ca(
        "nhi_phan_200_1k",
        "nhi_phan_200",
        1,
        {K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256, "content_type": "audio/ogg", "headers": {"set-cookie": "x=1", "server": "gia"}}]},
        "khong_doi_giu_nguyen_256_gia_tri_byte",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "nhi_phan_200_2k",
        "nhi_phan_200",
        2,
        {
            K1: [{"loai": "429"}],
            K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}],
        },
        "doi_K1_429_sang_K2_200",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "nhi_phan_200_3k",
        "nhi_phan_200",
        3,
        {
            K1: [{"loai": "403"}],
            K2: [{"loai": "429"}],
            K3: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}],
        },
        "doi_K1_403_K2_429_sang_K3_200",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )

    # 2) nhi_phan_dut_giua_luong (1/2/3 khoa)
    async def doc_nhi_phan_dut(ct: ChuyenTiepOpenAI) -> dict[str, Any]:
        ma, hd, noi_dung = await ct.noi(body_noi())
        dem = bytearray()
        ngoai_le = None
        try:
            async for khuc in noi_dung:
                dem.extend(khuc)
        except Exception as e:
            ngoai_le = type(e).__name__
        return {
            "status": ma,
            "headers": _chuan_hoa_headers(hd),
            "code": "stream_interrupted",
            "ngoai_le_nem_len": ngoai_le,
            "so_byte_truoc_dut": len(dem),
        }

    await chay_ca(
        "nhi_phan_dut_1k",
        "nhi_phan_dut_giua_luong",
        1,
        {K1: [{"loai": "dut_sau_byte_dau_nhi_phan", "exc_cls": httpx.RemoteProtocolError}]},
        "khong_doi_nem_lai_loi_khong_nuot",
        lambda ct, _t, _d: doc_nhi_phan_dut(ct),
    )
    await chay_ca(
        "nhi_phan_dut_2k",
        "nhi_phan_dut_giua_luong",
        2,
        {K1: [{"loai": "dut_sau_byte_dau_nhi_phan", "exc_cls": httpx.ReadError}], K2: [{"loai": "200_nhi_phan"}]},
        "khong_doi_sau_byte_dau_khong_thu_K2",
        lambda ct, _t, _d: doc_nhi_phan_dut(ct),
    )
    await chay_ca(
        "nhi_phan_dut_3k",
        "nhi_phan_dut_giua_luong",
        3,
        {
            K1: [{"loai": "429"}],
            K2: [{"loai": "dut_sau_byte_dau_nhi_phan", "exc_cls": httpx.RemoteProtocolError}],
            K3: [{"loai": "200_nhi_phan"}],
        },
        "doi_K1_429_sang_K2_sau_byte_dau_dut_khong_thu_K3",
        lambda ct, _t, _d: doc_nhi_phan_dut(ct),
    )

    # 3) nhi_phan_khach_huy (truoc va sau byte dau)
    async def huy_truoc_anext(ct: ChuyenTiepOpenAI) -> dict[str, Any]:
        ma, hd, luong = await ct.noi(body_noi())
        await luong.aclose()
        return {"status": ma, "headers": _chuan_hoa_headers(hd), "code": "cancelled_before_anext", "so_byte_da_doc": 0}

    await chay_ca(
        "nhi_phan_huy_truoc_anext_1k",
        "nhi_phan_khach_huy",
        1,
        {K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "khong_doi_dong_truoc_khi_lap",
        lambda ct, _t, _d: huy_truoc_anext(ct),
    )

    async def huy_luong_np(ct: ChuyenTiepOpenAI, *, sau_byte_dau: bool) -> dict[str, Any]:
        ma, hd, luong = await ct.noi(body_noi())
        da_doc = 0
        bi_huy = False
        task: asyncio.Task | None = None

        async def doc():
            nonlocal da_doc
            try:
                async for khuc in luong:
                    da_doc += len(khuc)
                    if sau_byte_dau:
                        asyncio.get_running_loop().call_later(0.02, task.cancel)
            finally:
                await luong.aclose()

        task = asyncio.create_task(doc())
        if not sau_byte_dau:
            await asyncio.sleep(0.02)
            task.cancel()
        try:
            await task
        except asyncio.CancelledError:
            bi_huy = True
        return {
            "status": ma,
            "headers": _chuan_hoa_headers(hd),
            "code": "cancelled",
            "da_huy": bi_huy,
            "so_byte_da_doc": da_doc,
        }

    await chay_ca(
        "nhi_phan_huy_truoc_byte_dau_2k",
        "nhi_phan_khach_huy",
        2,
        {K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256, "tre_truoc": 0.5}], K2: [{"loai": "200_nhi_phan"}]},
        "khong_doi_huy_truoc_byte_dau_aclose_upstream",
        lambda ct, _t, _d: huy_luong_np(ct, sau_byte_dau=False),
    )
    await chay_ca(
        "nhi_phan_huy_sau_byte_dau_3k",
        "nhi_phan_khach_huy",
        3,
        {
            K1: [{"loai": "429"}],
            K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256, "tre_giua": 0.5}],
            K3: [{"loai": "200_nhi_phan"}],
        },
        "doi_K1_429_sang_K2_huy_sau_byte_dau_khong_thu_K3",
        lambda ct, _t, _d: huy_luong_np(ct, sau_byte_dau=True),
    )

    # 4) kha_nang_cach_ly_va_phan_xu
    async def fn_cach_ly_noi_403_chat_ok(ct: ChuyenTiepOpenAI, _t, _d):
        ma1, hd1, raw1 = await ct.noi(body_noi())
        ma2, hd2, raw2 = await ct.chat({"model": "gia/m1", "messages": [{"role": "user", "content": "hi"}]}, stream=False)
        return {
            "status": ma2,
            "headers": _chuan_hoa_headers(hd2),
            "code": None,
            "noi_ket_qua": {"status": ma1, "code": _code_tu_ket_qua(ma1, raw1)},
            "chat_ket_qua": {"status": ma2, "body_tom_tat": _tom_tat_body_json(raw2)},
        }

    await chay_ca(
        "kn_cach_ly_noi_403_chat_van_chay",
        "kha_nang_cach_ly_va_phan_xu",
        1,
        {K1: [{"loai": "403"}, {"loai": "200_json"}]},
        "noi_403_chi_nghi_noi_chat_van_dung_K1_200",
        fn_cach_ly_noi_403_chat_ok,
    )

    async def fn_cach_ly_chat_429_noi_ok(ct: ChuyenTiepOpenAI, _t, _d):
        ma1, hd1, raw1 = await ct.chat({"model": "gia/m1", "messages": [{"role": "user", "content": "hi"}]}, stream=False)
        kq2 = await doc_nhi_phan_200(ct)
        return {
            "status": kq2["status"],
            "headers": kq2["headers"],
            "code": None,
            "chat_ket_qua": {"status": ma1, "code": _code_tu_ket_qua(ma1, raw1)},
            "noi_ket_qua": kq2,
        }

    await chay_ca(
        "kn_cach_ly_chat_429_noi_van_chay",
        "kha_nang_cach_ly_va_phan_xu",
        1,
        {K1: [{"loai": "429"}, {"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "chat_429_chi_nghi_chat_noi_van_dung_K1_200",
        fn_cach_ly_chat_429_noi_ok,
    )

    # 403 x 1/2/3 khoa
    await chay_ca(
        "kn_403_1k",
        "kha_nang_cach_ly_va_phan_xu",
        1,
        {K1: [{"loai": "403"}]},
        "khong_doi_nghi_24h_tra_403_no_key_permitted",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "kn_403_2k",
        "kha_nang_cach_ly_va_phan_xu",
        2,
        {K1: [{"loai": "403"}], K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "doi_K1_403_nghi_24h_sang_K2_200",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "kn_403_3k",
        "kha_nang_cach_ly_va_phan_xu",
        3,
        {K1: [{"loai": "403"}], K2: [{"loai": "403"}], K3: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "doi_K1_K2_403_nghi_24h_sang_K3_200",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )

    # 429 x 1/2/3 khoa
    await chay_ca(
        "kn_429_lan_dau_1k",
        "kha_nang_cach_ly_va_phan_xu",
        1,
        {K1: [{"loai": "429", "retry_after": "15"}]},
        "chua_tung_dung_duoc_429_nghi_24h_tra_403_no_key_permitted",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )

    async def fn_kn_429_2k_da_dung_duoc(ct: ChuyenTiepOpenAI, _t, _d):
        await doc_nhi_phan_200(ct)  # K1 -> 200 (dung_duoc=True)
        await doc_nhi_phan_200(ct)  # K2 -> 200 (dung_duoc=True)
        return await doc_nhi_phan_200(ct)  # K1 -> 429 (nghi 25s) -> K2 -> 200

    await chay_ca(
        "kn_429_2k_da_dung_duoc",
        "kha_nang_cach_ly_va_phan_xu",
        2,
        {K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}, {"loai": "429", "retry_after": "25"}], K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "K1_da_dung_duoc_429_nghi_theo_retry_after_25s_doi_K2_200",
        fn_kn_429_2k_da_dung_duoc,
    )
    await chay_ca(
        "kn_429_3k",
        "kha_nang_cach_ly_va_phan_xu",
        3,
        {
            K1: [{"loai": "429", "retry_after": "10"}],
            K2: [{"loai": "429", "retry_after": "20"}],
            K3: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}],
        },
        "doi_K1_K2_429_lan_dau_nghi_24h_sang_K3_200",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )

    # 400 x 1/2/3 khoa
    await chay_ca(
        "kn_400_1k",
        "kha_nang_cach_ly_va_phan_xu",
        1,
        {K1: [{"loai": "400_mang"}]},
        "khong_doi_tra_400_kem_goi_y_khong_danh_dau",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "kn_400_2k_phan_xu_200",
        "kha_nang_cach_ly_va_phan_xu",
        2,
        {K1: [{"loai": "400_dict"}], K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "doi_K1_400_sang_K2_200_danh_dau_K1_24h",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "kn_400_3k_phan_xu_200",
        "kha_nang_cach_ly_va_phan_xu",
        3,
        {K1: [{"loai": "400_mang"}], K2: [{"loai": "400_dict"}], K3: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "doi_K1_K2_400_sang_K3_200_danh_dau_K1_K2_24h",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )
    await chay_ca(
        "kn_400_3k_tat_ca_400",
        "kha_nang_cach_ly_va_phan_xu",
        3,
        {K1: [{"loai": "400_dict"}], K2: [{"loai": "400_dict"}], K3: [{"loai": "400_dict"}]},
        "ca_3_deu_400_khong_danh_dau",
        lambda ct, _t, _d: doc_nhi_phan_200(ct),
    )

    async def fn_kn_400_giu_co_dung_duoc(ct: ChuyenTiepOpenAI, _t, _d):
        await doc_nhi_phan_200(ct)  # K1 -> 200 (dung_duoc=True)
        await doc_nhi_phan_200(ct)  # K2 -> 200 (dung_duoc=True)
        return await doc_nhi_phan_200(ct)  # K1 -> 400 -> tra ngay, giu dung_duoc=True

    await chay_ca(
        "kn_400_2k_da_dung_duoc_giu_co",
        "kha_nang_cach_ly_va_phan_xu",
        2,
        {K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}, {"loai": "400_dict"}], K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}]},
        "khong_doi_K1_da_dung_duoc_tra_400_ngay_va_giu_co_dung_duoc",
        fn_kn_400_giu_co_dung_duoc,
    )

    # _loi_het_khoa 429 vs 403
    async def fn_het_khoa_429(ct: ChuyenTiepOpenAI, _t, _d):
        await doc_nhi_phan_200(ct)  # K1 -> 200
        await doc_nhi_phan_200(ct)  # K2 -> 200
        r3 = await doc_nhi_phan_200(ct)  # K1 -> 429 (30s), K2 -> 429 (45s) -> _loi_het_khoa 429
        r4 = await doc_nhi_phan_200(ct)  # ca 2 dang nghi -> _loi_het_khoa 429 cuc bo
        return {"luot_3": r3, "luot_4_cuc_bo": r4, "status": r4["status"], "headers": r4["headers"], "code": r4["code"], "body_tom_tat": r4["body_tom_tat"]}

    await chay_ca(
        "kn_loi_het_khoa_429",
        "kha_nang_cach_ly_va_phan_xu",
        2,
        {
            K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}, {"loai": "429", "retry_after": "30"}],
            K2: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}, {"loai": "429", "retry_after": "45"}],
        },
        "moi_khoa_da_dung_duoc_het_han_muc_429_tra_429_kem_retry_after",
        fn_het_khoa_429,
    )

    async def fn_het_khoa_403_hon_hop(ct: ChuyenTiepOpenAI, _t, _d):
        await doc_nhi_phan_200(ct)  # K1 -> 200 (dung_duoc=True)
        await doc_nhi_phan_200(ct)  # K2 -> 403 -> K1 -> 429 -> _loi_het_khoa 403
        return await doc_nhi_phan_200(ct)

    await chay_ca(
        "kn_loi_het_khoa_403_hon_hop",
        "kha_nang_cach_ly_va_phan_xu",
        2,
        {
            K1: [{"loai": "200_nhi_phan", "chunks": cac_khuc_256}, {"loai": "429", "retry_after": "30"}],
            K2: [{"loai": "403"}],
        },
        "co_khoa_bi_tu_choi_403_loi_het_khoa_tra_403_no_key_permitted",
        fn_het_khoa_403_hon_hop,
    )

    return {"moc_thoi_gian": MOC_THOI_GIAN, "tong_so_ca": len(ca), "ca": ca}


# ───────────── 3. COMBO DA NGUON ─────────────

class _LuongNguonGia:
    """Async iterator cho bước module giả của combo, ghi nhận aclose() trực tiếp."""

    def __init__(
        self,
        khuc_list: list[bytes],
        *,
        loi_sau_n: tuple[int, type[Exception], str] | None = None,
        tre_truoc: float = 0.0,
        tre_giua: float = 0.0,
    ) -> None:
        self.khuc_list = list(khuc_list)
        self.loi_sau_n = loi_sau_n
        self.tre_truoc = tre_truoc
        self.tre_giua = tre_giua
        self.da_aclose = False
        self.so_lan_aclose = 0
        self._idx = 0
        self._da_cho_dau = False

    def __aiter__(self):
        return self

    async def __anext__(self) -> bytes:
        if self.da_aclose:
            raise StopAsyncIteration
        if not self._da_cho_dau:
            self._da_cho_dau = True
            if self.tre_truoc > 0:
                await asyncio.sleep(self.tre_truoc)
        elif self.tre_giua > 0:
            await asyncio.sleep(self.tre_giua)
        if self.loi_sau_n is not None and self._idx == self.loi_sau_n[0]:
            _, exc_cls, msg = self.loi_sau_n
            raise exc_cls(msg)
        if self._idx >= len(self.khuc_list):
            await self.aclose()
            raise StopAsyncIteration
        khuc = self.khuc_list[self._idx]
        self._idx += 1
        return khuc

    async def aclose(self) -> None:
        self.da_aclose = True
        self.so_lan_aclose += 1


class _ModuleNguonGia:
    """Module giả dùng trực tiếp trong BoDieuPhoiCombo để kiểm soát từng mã HTTP/stream."""

    def __init__(self, mod_id: str, tien_to: str, kich_ban: list[dict[str, Any]], nhat_ky: list[dict[str, Any]]) -> None:
        self.mod_id = mod_id
        self.tien_to = tien_to
        self.kich_ban = list(kich_ban)
        self.nhat_ky = nhat_ky
        self._idx = 0

    async def chat(self, body: dict[str, Any], stream: bool = False):
        spec = self.kich_ban[self._idx] if self._idx < len(self.kich_ban) else self.kich_ban[-1]
        self._idx += 1
        luot = len(self.nhat_ky) + 1
        muc: dict[str, Any] = {
            "luot": luot,
            "nguon": self.mod_id,
            "tien_to": self.tien_to,
            "model": body.get("model"),
            "ket_qua_upstream": spec["loai"],
            "aclose": None,
        }
        self.nhat_ky.append(muc)
        if spec.get("tre_goi", 0.0) > 0:
            await asyncio.sleep(float(spec["tre_goi"]))
        loai = spec["loai"]
        if loai == "200_json":
            muc["aclose"] = True
            than = json.dumps(
                {
                    "id": f"cmpl-{self.tien_to}",
                    "object": "chat.completion",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": f"tu-{self.tien_to}"}, "finish_reason": "stop"}],
                },
                ensure_ascii=False,
            ).encode("utf-8")
            return 200, {"content-type": "application/json"}, than
        if loai == "200_sse":
            khuc = list(
                spec.get(
                    "chunks",
                    [
                        f'data: {{"choices":[{{"index":0,"delta":{{"content":"tu-{self.tien_to}"}}}}]}}\n\n'.encode("utf-8"),
                        b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n',
                        b"data: [DONE]\n\n",
                    ],
                )
            )
            luong = _LuongNguonGia(
                khuc,
                tre_truoc=float(spec.get("tre_truoc", 0.0)),
                tre_giua=float(spec.get("tre_giua", 0.0)),
            )
            muc["_luong_ref"] = luong
            return 200, {"content-type": "text/event-stream"}, luong
        if loai == "dut_sau_byte_dau_sse":
            khuc = [
                f'data: {{"choices":[{{"index":0,"delta":{{"content":"dau-{self.tien_to}"}}}}]}}\n\n'.encode("utf-8"),
                b'data: {"choices":[{"index":0,"delta":{"content":"sau"}}]}\n\n',
            ]
            exc_cls = spec.get("exc_cls", httpx.RemoteProtocolError)
            luong = _LuongNguonGia(khuc, loi_sau_n=(1, exc_cls, "combo stream drop"))
            muc["_luong_ref"] = luong
            return 200, {"content-type": "text/event-stream"}, luong
        if loai == "400_dict":
            muc["aclose"] = True
            than = json.dumps({"error": {"message": f"400 from {self.tien_to}", "type": "invalid_request_error", "code": 400}}).encode("utf-8")
            return 400, {"content-type": "application/json"}, than
        ma = int(spec.get("ma", loai))
        headers = {"content-type": "application/json"}
        if spec.get("retry_after") is not None:
            headers["retry-after"] = str(spec["retry_after"])
        muc["aclose"] = True
        than = json.dumps({"error": {"message": f"HTTP {ma} from {self.tien_to}", "code": ma}}).encode("utf-8")
        return ma, headers, than


class _SoGia:
    def __init__(self, anh_xa: dict[str, str]) -> None:
        self._anh_xa = anh_xa

    def tien_to_cua(self, id_: str) -> str:
        return self._anh_xa[id_]


def _tom_tat_combo_danh_dau(modules: list[str], models: list[str], combo_name: str) -> dict[str, Any]:
    cau_chi: dict[str, Any] = {}
    for m in modules:
        st = bo_cau_chi._states.get((m, "chat"))
        if st is not None:
            cau_chi[f"{m}:chat"] = {
                "trang_thai": bo_cau_chi.trang_thai(m, "chat"),
                "consecutive_failures": st["consecutive_failures"],
                "so_thanh_cong": st["so_thanh_cong"],
                "so_that_bai": st["so_that_bai"],
                "so_lan_mo": st["so_lan_mo"],
                "ma_loi_cuoi": st["ma_loi_cuoi"],
            }
    ha_bac: dict[str, Any] = {}
    for m, mdl in zip(modules, models):
        muc = bo_han_muc._nghi.get((m, mdl, "chat"))
        if muc is not None and bo_han_muc.dang_ha(m, mdl, "chat"):
            ha_bac[f"{m}|{mdl}|chat"] = {"dang_ha": True, "ma": muc[1]}
    return {
        "cau_chi": cau_chi,
        "ha_bac": ha_bac,
        "so_phien_dinh": bo_dinh_phien.count_for_combo(combo_name),
    }


def _dong_bo_aclose_combo(nhat_ky: list[dict[str, Any]]) -> list[bool | None]:
    ra: list[bool | None] = []
    for muc in nhat_ky:
        luong = muc.pop("_luong_ref", None)
        if luong is not None:
            muc["aclose"] = luong.da_aclose
        ra.append(muc.get("aclose"))
    return ra


async def _ghi_combo_da_nguon() -> dict[str, Any]:
    ca: list[dict[str, Any]] = []
    nguon_2 = [("mod-a", "pa", "pa/m1"), ("mod-b", "pb", "pb/m2")]
    nguon_3 = [("mod-a", "pa", "pa/m1"), ("mod-b", "pb", "pb/m2"), ("mod-c", "pc", "pc/m3")]

    def body_cb(ten_combo: str = "cb-test", stream: bool = False) -> dict[str, Any]:
        return {"model": f"combo/{ten_combo}", "messages": [{"role": "user", "content": "xin chao"}], "stream": stream}

    async def chay_combo_ca(
        cid: str,
        nhom: str,
        cau_hinh_nguon: list[tuple[str, str, str]],
        kich_ban_theo_nguon: dict[str, list[dict[str, Any]]],
        doi_luc_nao: str,
        fn,
        *,
        env_override: dict[str, str | None] | None = None,
    ) -> None:
        _reset_combo_state()
        nhat_ky: list[dict[str, Any]] = []
        mods: dict[str, _ModuleNguonGia] = {}
        anh_xa_so: dict[str, str] = {}
        theo_tien_to: dict[str, tuple[str, _ModuleNguonGia]] = {}
        for mod_id, tt, _ in cau_hinh_nguon:
            m = _ModuleNguonGia(mod_id, tt, kich_ban_theo_nguon[mod_id], nhat_ky)
            mods[mod_id] = m
            anh_xa_so[mod_id] = tt
            theo_tien_to[tt] = (mod_id, m)

        so = _SoGia(anh_xa_so)
        combo_def = {
            "ten": "cb-test",
            "mo_ta": "Combo test dot 6",
            "kha_nang": ["chat"],
            "buoc": [{"model": mdl, "bat": True} for _, _, mdl in cau_hinh_nguon],
        }
        req = SimpleNamespace(headers={"x-user": "nguoi-thu-1"}, state=SimpleNamespace())

        def phan_giai(model_str: str) -> tuple[str, Any]:
            tt = model_str.split("/", 1)[0]
            if tt not in theo_tien_to:
                raise LoiOpenAI(404, "Khong thay module", code="model_not_found")
            return theo_tien_to[tt]

        cb = BoDieuPhoiCombo("cb-test", combo_def, so, req, phan_giai=phan_giai)
        try:
            with _EnvTam(env_override or {}):
                ket_qua = await fn(cb, req, nhat_ky)
        finally:
            aclose_list = _dong_bo_aclose_combo(nhat_ky)
            danh_dau = _tom_tat_combo_danh_dau(
                [x[0] for x in cau_hinh_nguon],
                [x[2] for x in cau_hinh_nguon],
                "cb-test",
            )
            _reset_combo_state()

        ca.append(
            {
                "id": cid,
                "nhom": nhom,
                "so_nguon": len(cau_hinh_nguon),
                "thu_tu_thu": nhat_ky,
                "doi_luc_nao": doi_luc_nao,
                "ket_qua_khach": ket_qua,
                "danh_dau": danh_dau,
                "aclose": aclose_list,
            }
        )

    async def goi_cb_thuong(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        ma, hd, raw = await cb.chat(body_cb(), stream=False)
        return {
            "status": ma,
            "headers": _chuan_hoa_headers(hd),
            "code": _code_tu_ket_qua(ma, raw),
            "body_tom_tat": _tom_tat_body_json(raw),
        }

    async def goi_cb_stream(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        ma, hd, noi_dung = await cb.chat(body_cb(stream=True), stream=True)
        if isinstance(noi_dung, bytes):
            return {
                "status": ma,
                "headers": _chuan_hoa_headers(hd),
                "code": _code_tu_ket_qua(ma, noi_dung),
                "body_tom_tat": _tom_tat_body_json(noi_dung),
            }
        khuc_sse = await _thu_stream_sse(noi_dung)
        return {"status": ma, "headers": _chuan_hoa_headers(hd), "code": None, "cac_khuc_sse": khuc_sse}

    # 1) 200_thuong (2/3 nguon)
    await chay_combo_ca(
        "combo_200_thuong_2n",
        "200_thuong",
        nguon_2,
        {"mod-a": [{"loai": "200_json"}], "mod-b": [{"loai": "200_json"}]},
        "khong_doi_buoc_1_thanh_cong",
        goi_cb_thuong,
    )
    await chay_combo_ca(
        "combo_200_thuong_3n",
        "200_thuong",
        nguon_3,
        {"mod-a": [{"loai": "200_json"}], "mod-b": [{"loai": "200_json"}], "mod-c": [{"loai": "200_json"}]},
        "khong_doi_buoc_1_thanh_cong",
        goi_cb_thuong,
    )

    # 2) 200_stream (2/3 nguon)
    await chay_combo_ca(
        "combo_200_stream_2n",
        "200_stream",
        nguon_2,
        {"mod-a": [{"loai": "503", "ma": 503}], "mod-b": [{"loai": "200_sse"}]},
        "doi_truoc_byte_dau_pa_503_sang_pb_200_sse",
        goi_cb_stream,
    )
    await chay_combo_ca(
        "combo_200_stream_3n",
        "200_stream",
        nguon_3,
        {"mod-a": [{"loai": "429", "ma": 429}], "mod-b": [{"loai": "502", "ma": 502}], "mod-c": [{"loai": "200_sse"}]},
        "doi_truoc_byte_dau_pa_429_pb_502_sang_pc_200_sse",
        goi_cb_stream,
    )

    # 3) 400_phan_xu (2/3 nguon: 400->400 khong thu buoc 3; 400->200 ha bac)
    await chay_combo_ca(
        "combo_400_phan_xu_2n_400_200",
        "400_phan_xu",
        nguon_2,
        {"mod-a": [{"loai": "400_dict"}], "mod-b": [{"loai": "200_json"}]},
        "pa_400_pb_200_ha_bac_pa_400",
        goi_cb_thuong,
    )
    await chay_combo_ca(
        "combo_400_phan_xu_3n_400_400_dung",
        "400_phan_xu",
        nguon_3,
        {"mod-a": [{"loai": "400_dict"}], "mod-b": [{"loai": "400_dict"}], "mod-c": [{"loai": "200_json"}]},
        "pa_400_pb_400_ket_luan_loi_yeu_cau_khong_thu_pc",
        goi_cb_thuong,
    )
    await chay_combo_ca(
        "combo_400_phan_xu_3n_400_200",
        "400_phan_xu",
        nguon_3,
        {"mod-a": [{"loai": "400_dict"}], "mod-b": [{"loai": "200_json"}], "mod-c": [{"loai": "200_json"}]},
        "pa_400_pb_200_ha_bac_pa_400",
        goi_cb_thuong,
    )

    # 4) 404_413_501 (2/3 nguon, bo_qua khong tinh hong)
    await chay_combo_ca(
        "combo_404_413_501_2n",
        "404_413_501",
        nguon_2,
        {"mod-a": [{"loai": "404", "ma": 404}], "mod-b": [{"loai": "200_json"}]},
        "doi_pa_404_bo_qua_khong_tinh_hong_sang_pb_200",
        goi_cb_thuong,
    )
    await chay_combo_ca(
        "combo_404_413_501_3n",
        "404_413_501",
        nguon_3,
        {"mod-a": [{"loai": "413", "ma": 413}], "mod-b": [{"loai": "501", "ma": 501}], "mod-c": [{"loai": "200_json"}]},
        "doi_pa_413_pb_501_bo_qua_khong_tinh_hong_sang_pc_200",
        goi_cb_thuong,
    )

    # 5) 429_ha_bac (2/3 nguon)
    async def goi_cb_429_xep_lai(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        r1 = await goi_cb_thuong(cb, _req, _nk)
        r2 = await goi_cb_thuong(cb, _req, _nk)  # luot 2 pa dang ha bac -> goi pb truoc
        return {"luot_1": r1, "luot_2_pb_len_dau": r2, "status": r2["status"], "headers": r2["headers"], "code": r2["code"], "body_tom_tat": r2["body_tom_tat"]}

    await chay_combo_ca(
        "combo_429_ha_bac_2n",
        "429_ha_bac",
        nguon_2,
        {"mod-a": [{"loai": "429", "ma": 429, "retry_after": "30"}], "mod-b": [{"loai": "200_json"}, {"loai": "200_json"}]},
        "pa_429_ha_bac_30s_luot_2_uu_tien_pb",
        goi_cb_429_xep_lai,
    )
    await chay_combo_ca(
        "combo_429_ha_bac_3n",
        "429_ha_bac",
        nguon_3,
        {"mod-a": [{"loai": "429", "ma": 429, "retry_after": "20"}], "mod-b": [{"loai": "429", "ma": 429, "retry_after": "40"}], "mod-c": [{"loai": "200_json"}]},
        "pa_pb_429_ha_bac_sang_pc_200",
        goi_cb_thuong,
    )

    # 6) 401_403_mo_ngay (2/3 nguon)
    await chay_combo_ca(
        "combo_401_403_mo_ngay_2n",
        "401_403_mo_ngay",
        nguon_2,
        {"mod-a": [{"loai": "401", "ma": 401}], "mod-b": [{"loai": "200_json"}]},
        "pa_401_mo_cau_chi_ngay_sang_pb_200",
        goi_cb_thuong,
    )
    await chay_combo_ca(
        "combo_401_403_mo_ngay_3n",
        "401_403_mo_ngay",
        nguon_3,
        {"mod-a": [{"loai": "403", "ma": 403}], "mod-b": [{"loai": "401", "ma": 401}], "mod-c": [{"loai": "200_json"}]},
        "pa_403_pb_401_mo_cau_chi_ngay_sang_pc_200",
        goi_cb_thuong,
    )

    # 7) 5xx_cau_chi (2/3 nguon)
    async def goi_cb_5xx_3_lan(cb: BoDieuPhoiCombo, req, _nk) -> dict[str, Any]:
        ket = []
        for idx in range(1, 4):
            req.headers["x-user"] = f"nguoi-thu-{idx}"
            ma, hd, raw = await cb.chat(body_cb(), stream=False)
            ket.append({"status": ma, "headers": _chuan_hoa_headers(hd), "code": _code_tu_ket_qua(ma, raw), "body_tom_tat": _tom_tat_body_json(raw)})
        r3 = ket[-1]
        return {"luot_1": ket[0]["status"], "luot_2": ket[1]["status"], "luot_3": ket[2]["status"], "status": r3["status"], "headers": r3["headers"], "code": r3["code"], "body_tom_tat": r3["body_tom_tat"]}

    await chay_combo_ca(
        "combo_5xx_cau_chi_2n",
        "5xx_cau_chi",
        nguon_2,
        {"mod-a": [{"loai": "502", "ma": 502}, {"loai": "502", "ma": 502}, {"loai": "502", "ma": 502}], "mod-b": [{"loai": "200_json"}, {"loai": "200_json"}, {"loai": "200_json"}]},
        "3_loi_502_lien_tiep_mo_cau_chi_pa_pb_van_phuc_vu",
        goi_cb_5xx_3_lan,
    )
    await chay_combo_ca(
        "combo_5xx_cau_chi_3n",
        "5xx_cau_chi",
        nguon_3,
        {"mod-a": [{"loai": "500", "ma": 500}], "mod-b": [{"loai": "503", "ma": 503}], "mod-c": [{"loai": "200_json"}]},
        "pa_500_pb_503_tang_dem_loi_sang_pc_200",
        goi_cb_thuong,
    )

    # 8) khong_chan_lua_chon_cuoi (2/3 nguon)
    async def goi_cb_khong_chan_2n(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        # Luot 1: pa 401 -> mo cau chi, pb 200; Luot 2: pb 502 -> van thu lai pa (lua chon cuoi) -> pa 200
        await goi_cb_thuong(cb, _req, _nk)
        return await goi_cb_thuong(cb, _req, _nk)

    await chay_combo_ca(
        "combo_khong_chan_lua_chon_cuoi_2n",
        "khong_chan_lua_chon_cuoi",
        nguon_2,
        {"mod-a": [{"loai": "401", "ma": 401}, {"loai": "200_json"}], "mod-b": [{"loai": "200_json"}, {"loai": "502", "ma": 502}]},
        "pa_dang_mo_nhung_pb_502_van_thu_pa_lam_lua_chon_cuoi_200",
        goi_cb_khong_chan_2n,
    )

    async def goi_cb_khong_chan_3n(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        # Luot 1: pa 401 (mo), pb 200; Luot 2: pb 503, pc 403 (mo) -> pa 200 lam lua chon cuoi
        await goi_cb_thuong(cb, _req, _nk)
        return await goi_cb_thuong(cb, _req, _nk)

    await chay_combo_ca(
        "combo_khong_chan_lua_chon_cuoi_3n",
        "khong_chan_lua_chon_cuoi",
        nguon_3,
        {
            "mod-a": [{"loai": "401", "ma": 401}, {"loai": "200_json"}],
            "mod-b": [{"loai": "200_json"}, {"loai": "503", "ma": 503}],
            "mod-c": [{"loai": "403", "ma": 403}],
        },
        "pa_pc_mo_pb_503_van_thu_pa_lam_lua_chon_cuoi_200",
        goi_cb_khong_chan_3n,
    )

    # 9) loc_sach_thu_danh_sach_goc (2/3 nguon)
    async def goi_cb_loc_sach_2n(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        bo_cau_chi.mo_ngay("mod-a", "chat", 401, "da mo truoc")
        bo_han_muc.ha("mod-b", "pb/m2", "chat", 60.0, 429)
        return await goi_cb_thuong(cb, _req, _nk)

    await chay_combo_ca(
        "combo_loc_sach_thu_danh_sach_goc_2n",
        "loc_sach_thu_danh_sach_goc",
        nguon_2,
        {"mod-a": [{"loai": "200_json"}], "mod-b": [{"loai": "200_json"}]},
        "moi_buoc_yeu_thu_lai_danh_sach_goc_pa_pb_pa_200",
        goi_cb_loc_sach_2n,
    )

    async def goi_cb_loc_sach_3n(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        bo_cau_chi.mo_ngay("mod-a", "chat", 401, "da mo")
        bo_cau_chi.mo_ngay("mod-b", "chat", 403, "da mo")
        bo_han_muc.ha("mod-c", "pc/m3", "chat", 60.0, 429)
        return await goi_cb_thuong(cb, _req, _nk)

    await chay_combo_ca(
        "combo_loc_sach_thu_danh_sach_goc_3n",
        "loc_sach_thu_danh_sach_goc",
        nguon_3,
        {"mod-a": [{"loai": "502", "ma": 502}], "mod-b": [{"loai": "200_json"}], "mod-c": [{"loai": "200_json"}]},
        "moi_buoc_yeu_thu_lai_thu_tu_goc_pa_pb_pc_pa_502_pb_200",
        goi_cb_loc_sach_3n,
    )

    # 10) dut_sau_byte_dau (2/3 nguon)
    await chay_combo_ca(
        "combo_dut_sau_byte_dau_2n",
        "dut_sau_byte_dau",
        nguon_2,
        {"mod-a": [{"loai": "dut_sau_byte_dau_sse"}], "mod-b": [{"loai": "200_sse"}]},
        "khong_doi_nguon_sau_byte_dau_phat_stream_interrupted",
        goi_cb_stream,
    )
    await chay_combo_ca(
        "combo_dut_sau_byte_dau_3n",
        "dut_sau_byte_dau",
        nguon_3,
        {"mod-a": [{"loai": "503", "ma": 503}], "mod-b": [{"loai": "dut_sau_byte_dau_sse", "exc_cls": httpx.ReadError}], "mod-c": [{"loai": "200_sse"}]},
        "doi_pa_503_sang_pb_sau_byte_dau_dut_khong_doi_pc",
        goi_cb_stream,
    )

    # 11) qua_tran_timeout (2/3 nguon, WEB2API_COMBO_TOI_DA_GIAY)
    async def goi_cb_qua_tran(cb: BoDieuPhoiCombo, _req, _nk) -> dict[str, Any]:
        try:
            await cb.chat(body_cb(), stream=False)
        except LoiOpenAI as e:
            return {
                "status": e.ma,
                "headers": _chuan_hoa_headers(e.headers or {}),
                "code": e.code,
                "body_tom_tat": e.than,
            }
        raise RuntimeError("Ky vong LoiOpenAI 504 combo_timeout nhung khong nem")

    await chay_combo_ca(
        "combo_qua_tran_timeout_2n",
        "qua_tran_timeout",
        nguon_2,
        {"mod-a": [{"loai": "200_json", "tre_goi": 0.16}], "mod-b": [{"loai": "200_json"}]},
        "qua_tran_WEB2API_COMBO_TOI_DA_GIAY_0.08_tra_504_combo_timeout",
        goi_cb_qua_tran,
        env_override={"WEB2API_COMBO_TOI_DA_GIAY": "0.08"},
    )
    await chay_combo_ca(
        "combo_qua_tran_timeout_3n",
        "qua_tran_timeout",
        nguon_3,
        {"mod-a": [{"loai": "503", "ma": 503, "tre_goi": 0.1}], "mod-b": [{"loai": "200_json"}], "mod-c": [{"loai": "200_json"}]},
        "pa_cham_het_han_tong_truoc_pb_tra_504_combo_timeout",
        goi_cb_qua_tran,
        env_override={"WEB2API_COMBO_TOI_DA_GIAY": "0.08"},
    )

    # 12) khach_huy (truoc & sau byte dau, 2/3 nguon)
    async def goi_cb_huy(cb: BoDieuPhoiCombo, _req, _nk, *, sau_byte_dau: bool) -> dict[str, Any]:
        bi_huy = False
        da_nhan: list[str] = []
        ma = None
        hd: dict[str, str] = {}
        task: asyncio.Task | None = None

        async def chay():
            nonlocal ma, hd
            ma, hd, noi_dung = await cb.chat(body_cb(stream=True), stream=True)
            chuan = _luong_sse_chuan_hoa(noi_dung, giu_giay=15.0, dem_toi_da=1024 * 1024)
            async for khuc in chuan:
                da_nhan.append(khuc.decode("utf-8", errors="replace"))
                if sau_byte_dau:
                    asyncio.get_running_loop().call_later(0.02, task.cancel)

        task = asyncio.create_task(chay())
        if not sau_byte_dau:
            await asyncio.sleep(0.02)
            task.cancel()
        try:
            await task
        except asyncio.CancelledError:
            bi_huy = True
        return {
            "status": ma,
            "headers": _chuan_hoa_headers(hd),
            "code": "cancelled",
            "da_huy": bi_huy,
            "cac_khuc_sse_truoc_huy": da_nhan,
        }

    await chay_combo_ca(
        "combo_huy_truoc_byte_dau_2n",
        "khach_huy",
        nguon_2,
        {"mod-a": [{"loai": "200_sse", "tre_truoc": 0.5}], "mod-b": [{"loai": "200_sse"}]},
        "huy_truoc_byte_dau_o_pa_aclose_khong_goi_pb",
        lambda cb, r, n: goi_cb_huy(cb, r, n, sau_byte_dau=False),
    )
    await chay_combo_ca(
        "combo_huy_sau_byte_dau_2n",
        "khach_huy",
        nguon_2,
        {"mod-a": [{"loai": "200_sse", "tre_giua": 0.5}], "mod-b": [{"loai": "200_sse"}]},
        "huy_sau_byte_dau_o_pa_aclose_khong_goi_pb",
        lambda cb, r, n: goi_cb_huy(cb, r, n, sau_byte_dau=True),
    )
    await chay_combo_ca(
        "combo_huy_truoc_byte_dau_3n",
        "khach_huy",
        nguon_3,
        {"mod-a": [{"loai": "503", "ma": 503}], "mod-b": [{"loai": "200_sse", "tre_truoc": 0.5}], "mod-c": [{"loai": "200_sse"}]},
        "pa_503_doi_pb_huy_truoc_byte_dau_aclose_khong_goi_pc",
        lambda cb, r, n: goi_cb_huy(cb, r, n, sau_byte_dau=False),
    )
    await chay_combo_ca(
        "combo_huy_sau_byte_dau_3n",
        "khach_huy",
        nguon_3,
        {"mod-a": [{"loai": "429", "ma": 429}], "mod-b": [{"loai": "200_sse", "tre_giua": 0.5}], "mod-c": [{"loai": "200_sse"}]},
        "pa_429_doi_pb_huy_sau_byte_dau_aclose_khong_goi_pc",
        lambda cb, r, n: goi_cb_huy(cb, r, n, sau_byte_dau=True),
    )

    # 13) combo_boc_chuyen_tiep_nhieu_khoa (2/3 nguon)
    async def chay_combo_boc_ct(
        cid: str,
        cau_hinh_ct: list[tuple[str, str, str, list[str], dict[str, list[dict[str, Any]]]]],
        doi_luc_nao: str,
    ) -> None:
        _reset_combo_state()
        dong_ho = [MOC_THOI_GIAN]
        cts: list[tuple[str, ChuyenTiepOpenAI, TransportGia]] = []
        anh_xa_so: dict[str, str] = {}
        theo_tien_to: dict[str, tuple[str, ChuyenTiepOpenAI]] = {}
        for mod_id, tt, _mdl, khoa_ds, bang in cau_hinh_ct:
            tr = TransportGia(bang)
            ct = _tao_chuyen_tiep(khoa_ds, tr, dong_ho, tien_to=tt, ten=f"CT-{mod_id}")
            cts.append((mod_id, ct, tr))
            anh_xa_so[mod_id] = tt
            theo_tien_to[tt] = (mod_id, ct)

        so = _SoGia(anh_xa_so)
        combo_def = {
            "ten": "cb-ct",
            "mo_ta": "Combo boc ChuyenTiepOpenAI nhieu khoa",
            "kha_nang": ["chat"],
            "buoc": [{"model": mdl, "bat": True} for _, _, mdl, _, _ in cau_hinh_ct],
        }
        req = SimpleNamespace(headers={"x-user": "nguoi-thu-ct"}, state=SimpleNamespace())
        cb = BoDieuPhoiCombo("cb-ct", combo_def, so, req, phan_giai=lambda m: theo_tien_to[m.split("/", 1)[0]])
        try:
            ma, hd, raw = await cb.chat(body_cb("cb-ct"), stream=False)
            ket_qua = {
                "status": ma,
                "headers": _chuan_hoa_headers(hd),
                "code": _code_tu_ket_qua(ma, raw),
                "body_tom_tat": _tom_tat_body_json(raw),
            }
        finally:
            thu_tu_gop: list[dict[str, Any]] = []
            aclose_gop: list[bool | None] = []
            danh_dau_ct: dict[str, Any] = {}
            for mod_id, ct, tr in cts:
                await ct.dung()
                ac = tr.dong_bo_aclose()
                for muc in tr.nhat_ky:
                    thu_tu_gop.append({"nguon": mod_id, **muc})
                aclose_gop.extend(ac)
                danh_dau_ct[mod_id] = _tom_tat_danh_dau_ct(ct)
            danh_dau_cb = _tom_tat_combo_danh_dau(
                [x[0] for x in cau_hinh_ct],
                [x[2] for x in cau_hinh_ct],
                "cb-ct",
            )
            _reset_combo_state()

        ca.append(
            {
                "id": cid,
                "nhom": "combo_boc_chuyen_tiep_nhieu_khoa",
                "so_nguon": len(cau_hinh_ct),
                "thu_tu_thu": thu_tu_gop,
                "doi_luc_nao": doi_luc_nao,
                "ket_qua_khach": ket_qua,
                "danh_dau": {**danh_dau_cb, "chuyen_tiep_tung_nguon": danh_dau_ct},
                "aclose": aclose_gop,
            }
        )

    await chay_combo_boc_ct(
        "combo_boc_ct_2n",
        [
            ("mod-a", "pa", "pa/m1", [K1, K2], {K1: [{"loai": "429"}], K2: [{"loai": "401"}]}),
            ("mod-b", "pb", "pb/m2", [K1, K2, K3], {K1: [{"loai": "429"}], K2: [{"loai": "200_json"}], K3: [{"loai": "200_json"}]}),
        ],
        "pa_xoay_K1_429_K2_401_mo_cau_chi_pa_sang_pb_xoay_K1_429_K2_200",
    )
    await chay_combo_boc_ct(
        "combo_boc_ct_3n",
        [
            ("mod-a", "pa", "pa/m1", [K1, K2], {K1: [{"loai": "429"}], K2: [{"loai": "429"}]}),
            ("mod-b", "pb", "pb/m2", [K1, K2], {K1: [{"loai": "400_dict"}], K2: [{"loai": "400_dict"}]}),
            ("mod-c", "pc", "pc/m3", [K1, K2, K3], {K1: [{"loai": "404_model"}], K2: [{"loai": "200_json"}], K3: [{"loai": "200_json"}]}),
        ],
        "pa_het_429_pb_ca_2_400_pc_K1_404_K2_200_phan_xu_ha_bac_pb",
    )

    return {"moc_thoi_gian": MOC_THOI_GIAN, "tong_so_ca": len(ca), "ca": ca}


# ───────────── 4. TONG HOP & KIEM TRA AN TOAN ─────────────

def _thong_ke_tep(du_lieu: dict[str, Any], truong_so: str) -> dict[str, Any]:
    theo_nhom: dict[str, int] = {}
    theo_so: dict[str, int] = {}
    for muc in du_lieu["ca"]:
        nh = muc["nhom"]
        theo_nhom[nh] = theo_nhom.get(nh, 0) + 1
        so = str(muc[truong_so])
        theo_so[so] = theo_so.get(so, 0) + 1
    return {
        "tong": len(du_lieu["ca"]),
        "theo_nhom": theo_nhom,
        f"theo_{truong_so}": dict(sorted(theo_so.items(), key=lambda x: int(x[0]))),
    }


def _kiem_tra_chuoi_cam(van_ban: str, ten_tep: str) -> None:
    chuoi_cam = [str(ROOT), str(ROOT.parent), str(Path.home()), "thu-nghiem-dot6-"]
    for cam in chuoi_cam:
        if cam and cam in van_ban:
            raise RuntimeError(f"Phat hien chuoi cam trong {ten_tep}")


async def _chay_tat_ca() -> dict[str, Any]:
    EVIDENCE_DIR.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp_data:
        with _EnvTam({"WEB2API_DATA": tmp_data, "WEB2API_RUST_CHUAN_HOA_CHAT": "off", "WEB2API_RUST_LOI_OPENAI": "off"}):
            chat_data = await _ghi_chuyen_tiep_chat()
            nhi_phan_data = await _ghi_chuyen_tiep_nhi_phan()
            combo_data = await _ghi_combo_da_nguon()

    tep_va_du_lieu = [
        ("chuyen_tiep_chat.json", chat_data, "so_khoa"),
        ("chuyen_tiep_nhi_phan.json", nhi_phan_data, "so_khoa"),
        ("combo_da_nguon.json", combo_data, "so_nguon"),
    ]
    theo_tep: dict[str, Any] = {}
    tong_ca = 0
    for ten_tep, du_lieu, truong_so in tep_va_du_lieu:
        van_ban = json.dumps(du_lieu, ensure_ascii=False, indent=2) + "\n"
        _kiem_tra_chuoi_cam(van_ban, ten_tep)
        (EVIDENCE_DIR / ten_tep).write_text(van_ban, encoding="utf-8")
        tk = _thong_ke_tep(du_lieu, truong_so)
        theo_tep[ten_tep] = tk
        tong_ca += tk["tong"]

    tong_hop = {
        "moc_thoi_gian": MOC_THOI_GIAN,
        "tong_so_ca": tong_ca,
        "theo_tep": theo_tep,
        "kiem_tra_an_toan": {
            "khong_duong_dan_may_that": True,
            "khong_khoa_chua_che": True,
            "xac_dinh_100_phan_tram": True,
        },
    }
    van_ban_th = json.dumps(tong_hop, ensure_ascii=False, indent=2) + "\n"
    _kiem_tra_chuoi_cam(van_ban_th, "tong_hop.json")
    (EVIDENCE_DIR / "tong_hop.json").write_text(van_ban_th, encoding="utf-8")
    return tong_hop


def main() -> None:
    tong_hop = asyncio.run(_chay_tat_ca())
    print(json.dumps(tong_hop, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
