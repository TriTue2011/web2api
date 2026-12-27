// Kiểu chữ của tin gửi: chỉ nhận mã Zalo hiểu và nằm trong văn bản; Zalo từ chối thì còn chữ thuần, mạng đứt thì không gửi lại.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

process.env.ZALO_ADAPTER = 'gia';
const { taoDichVu } = await import('../server.js');
const { guiCoKieu } = await import('../zalo-client.js');

const KHOA = 'khoa-gia-dung-de-test-kieu-chu-0123456789';

test('gui-tin: chuyen dung doan kieu, bo doan sai khuon', async () => {
  const daGui = [];
  const client = {
    che_do: 'gia-test', sanSang: () => true, dangNhap: () => true, layHoSo: () => null,
    khoiPhucTuLuuTru: async () => false, onTin: () => {}, guiTin: async (t) => { daGui.push(t); },
  };
  const dv = await taoDichVu({
    cauHinh: { cong: 0, may: '127.0.0.1', khoa: KHOA, thuMucDuLieu: fs.mkdtempSync(path.join(os.tmpdir(), 'zalo-kieu-')) },
    client,
  });
  const cong = await dv.nghe();
  const dung = { start: 0, len: 4, st: 'c_db342e,b,f_18' };
  const r = await fetch(`http://127.0.0.1:${cong}/gui-tin`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${KHOA}`, 'Content-Type': 'application/json' },
    body: JSON.stringify({
      thread_id: '1', van_ban: '📝 A',
      kieu_chu: [{ ...dung, la: 1 }, { start: 3, len: 9, st: 'b' }, { start: 0, len: 1, st: 'b","x":"' }, null, { start: -1, len: 1, st: 'b' }],
    }),
  });
  assert.equal(r.status, 200);
  assert.deepEqual(daGui.map((t) => t.kieu_chu), [[dung]]);
  await dv.dong?.();
});

test('guiCoKieu: bi tu choi thi gui chu thuan, loi mang thi khong gui lai', async () => {
  const zca = (code) => Object.assign(new Error('x'), { name: 'ZcaApiError', code });
  const hetGio = new DOMException('x', 'TimeoutError');
  assert.ok(Number.isInteger(hetGio.code));
  for (const [loi, mong] of [[zca(114), 2], [zca(null), 1], [new Error('fetch failed'), 1], [hetGio, 1]]) {
    const da = [];
    const gui = async (nd) => { da.push(nd); if (da.length === 1) throw loi; };
    const kq = guiCoKieu(gui, 'chao', [{ start: 0, len: 4, st: 'b' }]);
    if (mong === 2) await kq; else await assert.rejects(kq);
    assert.equal(da.length, mong);
    if (mong === 2) assert.equal(da[1], 'chao');
  }
});
