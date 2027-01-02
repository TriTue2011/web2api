// Hợp đồng hiện tại chưa có đường HTTP quản lý kỹ năng.
import { trong } from '../bo-phan.js';

export function ve(choDat, nguCanh) {
  if (nguCanh?.tinHieuHuy?.huy) return () => {};

  const noiDung = trong('Chưa có gì ở đây');
  noiDung.classList.add('ht-ky-nang');
  choDat.replaceChildren(noiDung);

  return () => {
    noiDung.remove();
  };
}
