// Lệnh gửi thiết bị: dùng chung cho trang Nhà, Camera và Nhạc.
// Máy chủ có thể trả mã 200 với {ok:false, loi:"…"}: coi như hỏng.
const K = window.Khung;

function kiem(j) {
  if (j && j.ok === false) {
    const e = new Error(j.loi || j.message || 'Thiết bị không làm được việc này.');
    e.code = j.code || j.ma_loi;
    throw e;
  }
  return j;
}

// Mức nguy hiểm dùng chung: rui_ro của tính năng nếu có, không thì
// rui_ro của thiết bị; giá trị 'nguy_hiem' thì phải hỏi lại trước.
export function nguyHiemThietBi(tb, tn) {
  return (tn?.rui_ro ?? tb?.rui_ro) === 'nguy_hiem';
}

// lenh(id, hanh_dong, tham_so, xac_nhan, tuyChon?) → phản hồi máy chủ.
// tuyChon.keepalive: duy trì yêu cầu khi rời tài liệu (chốt mức cuối).
export async function lenh(id, hanh_dong, tham_so, xac_nhan, tuyChon) {
  const json = { hanh_dong };
  if (tham_so !== undefined && tham_so !== null) json.tham_so = tham_so;
  if (xac_nhan) json.xac_nhan = true;
  const { j } = await K.goi(`api/thiet-bi/${encodeURIComponent(id)}/hanh-dong`,
    { method: 'POST', json, keepalive: !!tuyChon?.keepalive });
  return kiem(j);
}

export async function docThietBi(id) {
  const { j } = await K.goi(`api/thiet-bi/${encodeURIComponent(id)}`);
  kiem(j);
  return (j && (j.thiet_bi || j.thuc_the || j)) || null;
}

export async function xacNhanThietBi(id, bam_dinh_nghia) {
  const json = {};
  if (bam_dinh_nghia !== undefined && bam_dinh_nghia !== null) json.bam_dinh_nghia = bam_dinh_nghia;
  const { j } = await K.goi(`api/thiet-bi/${encodeURIComponent(id)}/xac-nhan`, { method: 'POST', json });
  return kiem(j);
}

export async function datPhongThietBi(id, khu) {
  const { j } = await K.goi(`api/thiet-bi/${encodeURIComponent(id)}/phong`, { method: 'PUT', json: { khu } });
  return kiem(j);
}
