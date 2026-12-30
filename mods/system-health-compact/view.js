({
  mount(root, options) {
    root.className = 'system-health-compact';
    root.setAttribute('role', 'group');
    root.setAttribute('aria-label', 'System health');
    root.innerHTML = `
      <span class="health-reading" data-health-reading="cpu">
        <span class="health-label">CPU</span>
        <b class="health-value">—</b>
        <i class="health-meter" aria-hidden="true"></i>
      </span>
      <span class="health-separator" aria-hidden="true"></span>
      <span class="health-reading" data-health-reading="ram">
        <span class="health-label">RAM</span>
        <b class="health-value">—</b>
        <i class="health-meter" aria-hidden="true"></i>
      </span>
      <span class="health-network-group"${options && options['show-network'] === false ? ' hidden' : ''}>
        <span class="health-separator" aria-hidden="true"></span>
        <span class="health-reading health-network" data-health-reading="network">
          <span class="health-label">NET</span>
          <b class="health-value">—</b>
        </span>
      </span>`;
    root._systemHealth = {
      cpu: root.querySelector('[data-health-reading="cpu"]'),
      ram: root.querySelector('[data-health-reading="ram"]'),
      network: root.querySelector('[data-health-reading="network"]'),
      networkGroup: root.querySelector('.health-network-group'),
    };
    return () => { delete root._systemHealth; };
  },

  view(root, model) {
    const nodes = root._systemHealth;
    if (!nodes || !model) return;

    const renderUsage = (node, value, warning, label) => {
      const available = Number.isFinite(value);
      const percentage = available ? Math.max(0, Math.min(100, Math.round(value))) : 0;
      node.querySelector('.health-value').textContent = available ? `${percentage}%` : '—';
      node.style.setProperty('--usage', `${percentage}%`);
      node.classList.toggle('is-warning', available && warning);
      node.title = available ? `${label}: ${percentage}%` : `${label}: waiting for data`;
    };

    renderUsage(nodes.cpu, model.cpu, model.cpuWarning, 'CPU usage');
    renderUsage(nodes.ram, model.ram, model.ramWarning, 'Memory usage');
    nodes.networkGroup.hidden = model.showNetwork === false;
    nodes.network.querySelector('.health-value').textContent = model.networkText || '—';
    nodes.network.classList.toggle('is-offline', model.networkOnline === false);
    nodes.network.title = model.networkTitle || 'Network: waiting for data';

    const cpuText = Number.isFinite(model.cpu) ? `${Math.round(model.cpu)} percent` : 'waiting';
    const ramText = Number.isFinite(model.ram) ? `${Math.round(model.ram)} percent` : 'waiting';
    const networkText = model.showNetwork === false ? '' : `, ${model.networkTitle || 'network waiting'}`;
    root.setAttribute('aria-label', `System health, CPU ${cpuText}, memory ${ramText}${networkText}`);
  },
})
