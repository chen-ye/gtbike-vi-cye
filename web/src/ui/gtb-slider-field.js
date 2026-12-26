import { LitElement, html, nothing } from 'lit';

/**
 * @typedef {{ label: string; value: number; active?: boolean; title?: string; testId?: string; disabled?: boolean }} SliderPreset
 * @typedef {'default' | 'compact'} SliderDensity
 */

let nextSliderId = 0;

/**
 * Light DOM range slider field emitting `gtb-input` and `gtb-preset`.
 */
export class GtbSliderField extends LitElement {
  static properties = {
    inputId: { type: String, attribute: 'input-id' },
    label: { type: String },
    value: { type: Number },
    min: { type: Number },
    max: { type: Number },
    step: { type: Number },
    displayValue: { type: String, attribute: 'display-value' },
    readoutClass: { type: String, attribute: 'readout-class' },
    caption: { type: String },
    density: { type: String },
    disabled: { type: Boolean },
    inputTestId: { type: String, attribute: 'input-test-id' },
    presets: { attribute: false },
  };

  #fallbackId = `gtb-slider-${nextSliderId++}`;

  createRenderRoot() {
    return this;
  }

  constructor() {
    super();
    this.inputId = '';
    this.label = '';
    this.value = 0;
    this.min = 0;
    this.max = 100;
    this.step = 1;
    this.displayValue = '';
    this.readoutClass = '';
    this.caption = '';
    /** @type {SliderDensity} */
    this.density = 'default';
    this.disabled = false;
    this.inputTestId = '';
    /** @type {readonly SliderPreset[]} */
    this.presets = [];
  }

  /** @param {Event} ev */
  #onInput(ev) {
    const input = /** @type {HTMLInputElement} */ (ev.currentTarget);
    const nextValue = Number(input.value);
    if (!Number.isFinite(nextValue)) return;
    this.value = nextValue;
    this.dispatchEvent(
      new CustomEvent('gtb-input', {
        detail: { value: nextValue },
        bubbles: true,
        composed: true,
      }),
    );
  }

  /** @param {SliderPreset} preset */
  #onPreset(preset) {
    if (this.disabled || preset.disabled) return;
    this.dispatchEvent(
      new CustomEvent('gtb-preset', {
        detail: { value: preset.value, preset },
        bubbles: true,
        composed: true,
      }),
    );
  }

  render() {
    const id = this.inputId || this.#fallbackId;
    const rowClass = `control-row${this.density === 'compact' ? ' is-compact' : ''}`;
    const readoutCls = `control-readout${this.readoutClass ? ` ${this.readoutClass}` : ''}`;
    return html`
      <div class=${rowClass}>
        <div class="control-head">
          <label for=${id}>${this.label}</label>
          ${this.displayValue !== '' ? html`<span class=${readoutCls}>${this.displayValue}</span>` : nothing}
        </div>
        <input
          id=${id}
          type="range"
          min=${String(this.min)}
          max=${String(this.max)}
          step=${String(this.step)}
          .value=${String(this.value)}
          data-testid=${this.inputTestId || nothing}
          ?disabled=${this.disabled}
          @input=${this.#onInput}
        />
        ${
          this.presets.length > 0
            ? html`
              <div class="preset-row">
                ${this.presets.map(
                  (preset) => html`
                    <button
                      type="button"
                      class="keycap compact${preset.active ? ' is-selected' : ''}"
                      aria-pressed=${preset.active != null ? String(Boolean(preset.active)) : nothing}
                      title=${preset.title || nothing}
                      data-testid=${preset.testId || nothing}
                      ?disabled=${this.disabled || Boolean(preset.disabled)}
                      @click=${() => this.#onPreset(preset)}
                    >
                      ${preset.label}
                    </button>
                  `,
                )}
              </div>
            `
            : nothing
        }
        ${this.caption ? html`<p class="control-caption">${this.caption}</p>` : nothing}
      </div>
    `;
  }
}

if (!customElements.get('gtb-slider-field')) {
  customElements.define('gtb-slider-field', GtbSliderField);
}
