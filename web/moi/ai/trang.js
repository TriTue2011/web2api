// Trang AI: nhà cung cấp và tài khoản, hạn mức, combo, AI trong nhà, riêng tư.
export default {
  ten: 'AI',
  tab: [
    { ma: 'nha-cung-cap', ten: 'Nhà cung cấp', nap: () => import('./nha-cung-cap.js') },
    { ma: 'han-muc', ten: 'Hạn mức', nap: () => import('./han-muc.js') },
    { ma: 'combo', ten: 'Combo', nap: () => import('./combo.js') },
    { ma: 'trong-nha', ten: 'AI trong nhà', nap: () => import('./trong-nha.js') },
    { ma: 'rieng-tu', ten: 'Riêng tư', nap: () => import('./rieng-tu.js') },
  ],
};
