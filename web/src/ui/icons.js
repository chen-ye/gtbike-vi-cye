import { svg } from 'lit';

/** @param {boolean} [collapsed] */
export function renderChevronIcon(collapsed = false) {
  return svg`
    <svg class="gtb-icon-chevron ${collapsed ? 'is-collapsed' : ''}" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  `;
}

export function renderCloseIcon() {
  return svg`
    <svg class="gtb-icon-close" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
    </svg>
  `;
}

export function renderArrowUpIcon() {
  return svg`
    <svg class="gtb-icon-arrow" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M8 12.5v-9M4.5 7L8 3.5 11.5 7" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  `;
}

export function renderArrowDownIcon() {
  return svg`
    <svg class="gtb-icon-arrow" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M8 3.5v9M4.5 9L8 12.5 11.5 9" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  `;
}
