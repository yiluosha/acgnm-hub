// 平板與區網分享: switch, pairing window with QR code, paired devices. Settings page section + sidebar mark.
import { h, clear, modal, toast, toastErr, confirmBox, promptBox, relTime } from '../util.js';
import { call, listen, bus } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';

export async function renderShare(body, { row, group }) {
  const st = await call('share.status');
  const sw = h('input', { type: 'checkbox', checked: st.on, onchange: async () => {
    sw.disabled = true;
    try { await call('share.set', { on: sw.checked }); bus.emit('share'); } catch (e) { toastErr(e); }
    router.refresh();
  } });
  body.append(group('平板與區網分享',
    row('開啟區網分享', '同一個 Wi-Fi 裡，配對過的平板可以用瀏覽器看作品庫、播放這台電腦的影片；進度、評分、留言兩邊共用。這台電腦要開著這個程式。', h('label.switch', sw, h('span'))),
    st.on ? row('平板要開的網址', st.urls.length ? '只有同一個區域網路的裝置連得到。' : '目前沒有連到私人區域網路。學校或公共 Wi-Fi 請改用 Windows 的「行動熱點」，說明在下方。',
      h('div.share-urls', st.urls.map((u, i) => h('div', h('code', u.url), u.hotspot ? h('span.muted', '行動熱點') : i > 0 ? h('span.muted', '其他網路介面') : null)))) : null,
    st.on ? row('配對新裝置', '每台裝置只要配對一次。', h('button.btn.primary.sm', { onclick: () => pairDialog(st), disabled: !st.urls.length, html: icon('plus') + '配對新裝置' })) : null,
  ));
  if (st.devices.length) {
    body.append(group('已配對的裝置', ...st.devices.map((d) => row(d.name, d.lastSeen ? `上次連線 ${relTime(d.lastSeen)}` : '還沒連過', h('div.row',
      h('button.btn.sm.ghost', { onclick: async () => { const n = await promptBox('裝置名稱', { value: d.name }); if (n?.trim()) { try { await call('share.rename', { id: d.id, name: n }); router.refresh(); } catch (e) { toastErr(e); } } } }, '改名'),
      h('button.btn.sm.danger', { onclick: async () => {
        if (!(await confirmBox(`移除「${d.name}」？`, '那台裝置會立刻斷線，要重新配對才能再連。', { danger: true, ok: '移除' }))) return;
        try { await call('share.revoke', { id: d.id }); router.refresh(); } catch (e) { toastErr(e); }
      } }, '移除'))))));
  }
  body.append(h('details.share-help', h('summary', '連不上，或想知道安不安全'),
    h('p', h('b', 'Windows 防火牆：'), '第一次開啟時 Windows 會問要不要允許 ACGNM Hub 使用網路，請允許「私人網路」。按錯了可以到「Windows 安全性 → 防火牆與網路保護 → 允許應用程式通過防火牆」修改。家裡的 Wi-Fi 如果被設成「公用」，也請改成「私人」。'),
    h('p', h('b', '學校、旅館等公共 Wi-Fi：'), '通常不讓裝置互相連線。可以改開 Windows 的「行動熱點」，讓平板連到這台電腦。'),
    h('p', h('b', '誰看得到：'), '只有配對過、而且在同一個私人網段的裝置。平板看不到檔案路徑，也不能改設定、刪作品或開啟其他檔案。'),
    h('p', h('b', '沒有加密：'), '區網裡用的是 http。同一個 Wi-Fi 裡有心人理論上能攔截內容，所以請只在信任的網路開啟。')));
}

function pairDialog(st) {
  let timer = 0;
  let base = st.urls[0]?.url;
  const known = new Set(st.devices.map((d) => d.id));
  let stop = () => {};
  modal((close) => {
    const box = h('div.pair-box');
    async function begin() {
      clearInterval(timer);
      try {
        const p = await call('share.pair', { url: base });
        const code = `${p.code.slice(0, 3)} ${p.code.slice(3)}`;
        const left = h('span.num');
        let s = p.seconds;
        const tick = () => {
          left.textContent = `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
          if (s-- <= 0) { clearInterval(timer); clear(box).append(h('p.muted', '配對碼過期了。'), h('button.btn.primary', { onclick: begin }, '產生新的')); }
        };
        clear(box).append(
          h('div.qr', { html: p.qr }),
          h('div.pair-side',
            h('ol', h('li', '平板連到同一個 Wi-Fi'), h('li', '用平板相機掃描左邊的 QR code'), h('li', '或在 Chrome 開啟 ', h('code', p.url), ' 並輸入：')),
            h('div.pair-code.num', code),
            h('div.muted', '剩 ', left, '，只能用一次')));
        tick();
        timer = setInterval(tick, 1000);
      } catch (e) { toastErr(e); close(); }
    }
    const check = async () => {
      const now = await call('share.status').catch(() => null);
      const d = now?.devices.find((x) => !known.has(x.id));
      if (d) { close(); toast(`已配對「${d.name}」`); router.refresh(); } else if (now && !now.pairing) { clearInterval(timer); clear(box).append(h('p.muted', '輸入錯誤太多次，這組配對碼已作廢。'), h('button.btn.primary', { onclick: begin }, '產生新的')); }
    };
    stop = listen('share', check);
    begin();
    return h('div.stack', h('h2', '配對新裝置'),
      st.urls.length > 1 ? h('select.select', { onchange: (e) => { base = e.target.value; begin(); } }, st.urls.map((u) => h('option', { value: u.url }, u.url + (u.hotspot ? '（行動熱點）' : '')))) : null,
      box, h('div.foot', h('button.btn', { onclick: () => close() }, '關閉')));
  }, { wide: true, onClose: () => { clearInterval(timer); stop(); call('share.pairCancel').catch(() => {}); } });
}

/** Small mark in the sidebar while sharing is on, so it's never on unnoticed. */
export function shareMark() {
  const el = h('button.nav-item.share-mark.hidden', { title: '區網分享開啟中', onclick: () => router.go('settings', { section: 'share' }), html: icon('tablet') + '<span>區網分享中</span>' });
  const update = async () => { try { el.classList.toggle('hidden', !(await call('share.status')).on); } catch {} };
  bus.on('share', update);
  listen('share', update);
  update();
  return el;
}
