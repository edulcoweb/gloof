let healthOptions = {
  showNetwork: true,
  networkMode: 'both',
  warningThreshold: 80,
};

const healthState = {
  cpu: null,
  ram: null,
  network: null,
};

function healthPercentage(value) {
  const number = Number(value);
  return Number.isFinite(number) ? Math.max(0, Math.min(100, Math.round(number))) : null;
}

function healthRate(value) {
  const bytes = Math.max(0, Number(value) || 0);
  if (bytes < 1024) return `${Math.round(bytes)} B/s`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB/s`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB/s`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB/s`;
}

function compactHealthRate(value) {
  return healthRate(value)
    .replace(' B/s', 'B')
    .replace(' KB/s', 'K')
    .replace(' MB/s', 'M')
    .replace(' GB/s', 'G');
}

function postHealthModel() {
  const network = healthState.network;
  const online = network && typeof network.online === 'boolean' ? network.online : null;
  const down = network ? Math.max(0, Number(network.down) || 0) : 0;
  const up = network ? Math.max(0, Number(network.up) || 0) : 0;
  let networkText = '—';
  if (online === false) {
    networkText = 'offline';
  } else if (online === true) {
    if (healthOptions.networkMode === 'download') networkText = `↓${compactHealthRate(down)}`;
    else if (healthOptions.networkMode === 'upload') networkText = `↑${compactHealthRate(up)}`;
    else networkText = `↓${compactHealthRate(down)} ↑${compactHealthRate(up)}`;
  }

  self.post({
    cpu: healthState.cpu,
    ram: healthState.ram,
    cpuWarning: healthState.cpu !== null && healthState.cpu >= healthOptions.warningThreshold,
    ramWarning: healthState.ram !== null && healthState.ram >= healthOptions.warningThreshold,
    showNetwork: healthOptions.showNetwork,
    networkOnline: online,
    networkText,
    networkTitle: online === false
      ? 'Network: offline'
      : online === true
        ? `Download ${healthRate(down)} · Upload ${healthRate(up)}`
        : 'Network: waiting for data',
  });
}

self.handlers = {
  mount(options) {
    const threshold = Number(options && options['warning-threshold']);
    const networkMode = options && options['network-mode'];
    healthOptions = {
      showNetwork: !options || options['show-network'] !== false,
      networkMode: ['both', 'download', 'upload'].includes(networkMode) ? networkMode : 'both',
      warningThreshold: Number.isFinite(threshold) ? Math.max(50, Math.min(100, threshold)) : 80,
    };
    postHealthModel();
  },

  data(topic, payload) {
    if (!payload || typeof payload !== 'object') return;
    if (topic === 'cpu') healthState.cpu = healthPercentage(payload.pct);
    else if (topic === 'ram') healthState.ram = healthPercentage(payload.pct);
    else if (topic === 'net') healthState.network = payload;
    else return;
    postHealthModel();
  },

  unmount() {
    healthState.cpu = null;
    healthState.ram = null;
    healthState.network = null;
  },
};
