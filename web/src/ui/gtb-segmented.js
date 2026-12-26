import { LitElement, html, nothing } from 'lit';

/**
 * @typedef {'sky' | 'amber' | 'green'} SegmentTone
 * @typedef {{ value: string; label: string; title?: string; tone?: SegmentTone; disabled?: boolean; testId?: string }} SegmentOption
 * @typedef {'default' | 'compact'} SegmentedSize
 * @typedef {'group' | 'tablist'} SegmentedRoleMode
 */

/**
 * Light DOM segmented control emitting `gtb-change` (`CustomEvent<{ value: string }>`).
 */
export class GtbSegmented extends LitElement {
  static properties = {
    options: { attribute: false },
    value: { type: String },
    full: { type: Boolean, reflect: true },
    size: { type: String },
    roleMode: { type: String, attribute: 'role-mode' },
    label: { type: String },
    labelledBy: { type: String, attribute: 'labelled-by' },
    disabled: { type: Boolean },
  };

  createRenderRoot() {
    return this;
  }

  constructor() {
    super();
    /** @type {readonly SegmentOption[]} */
    this.options = [];
    this.value = '';
    this.full = false;
    /** @type {SegmentedSize} */
    this.size = 'default';
    /** @type {SegmentedRoleMode} */
    this.roleMode = 'group';
    this.label = '';
    this.labelledBy = '';
    this.disabled = false;
  }

  /** @param {SegmentOption} opt */
  #onSelect(opt) {
    if (this.disabled || opt.disabled || opt.value === this.value) return;
    this.dispatchEvent(
      new CustomEvent('gtb-change', {
        detail: { value: opt.value },
        bubbles: true,
        composed: true,
      }),
    );
  }

  render() {
    const isTablist = this.roleMode === 'tablist';
    const groupClass = `seg-control${this.full ? ' is-full' : ''}${this.size === 'compact' ? ' is-compact' : ''}`;
    return html`
      <div
        class=${groupClass}
        role=${isTablist ? 'tablist' : 'group'}
        aria-label=${this.label || nothing}
        aria-labelledby=${this.labelledBy || nothing}
      >
        ${this.options.map((opt) => {
          const active = opt.value === this.value;
          const toneClass = opt.tone ? ` tone-${opt.tone}` : '';
          const btnClass = `seg-btn${active ? ' is-active' : ''}${toneClass}`;
          return html`
            <button
              type="button"
              class=${btnClass}
              role=${isTablist ? 'tab' : nothing}
              aria-pressed=${isTablist ? nothing : String(active)}
              aria-selected=${isTablist ? String(active) : nothing}
              title=${opt.title || nothing}
              data-testid=${opt.testId || nothing}
              ?disabled=${this.disabled || Boolean(opt.disabled)}
              @click=${() => this.#onSelect(opt)}
            >
              ${opt.label}
            </button>
          `;
        })}
      </div>
    `;
  }
}

if (!customElements.get('gtb-segmented')) {
  customElements.define('gtb-segmented', GtbSegmented);
}
