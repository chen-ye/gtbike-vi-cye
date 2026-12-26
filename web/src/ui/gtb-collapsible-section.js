import { LitElement, html, nothing } from 'lit';
import { renderChevronIcon } from './icons.js';

/**
 * Light DOM flat collapsible section emitting `gtb-toggle` (`CustomEvent<{ open: boolean }>`).
 */
export class GtbCollapsibleSection extends LitElement {
  static properties = {
    label: { type: String },
    open: { type: Boolean, reflect: true },
    summary: { type: String },
    summaryAccent: { type: Boolean, attribute: 'summary-accent' },
    toggleTestId: { type: String, attribute: 'toggle-test-id' },
    summaryTestId: { type: String, attribute: 'summary-test-id' },
    bodyTestId: { type: String, attribute: 'body-test-id' },
    body: { attribute: false },
  };

  createRenderRoot() {
    return this;
  }

  constructor() {
    super();
    this.label = '';
    this.open = false;
    this.summary = '';
    this.summaryAccent = false;
    this.toggleTestId = '';
    this.summaryTestId = '';
    this.bodyTestId = '';
    /** @type {import('lit').TemplateResult | string | null} */
    this.body = null;
  }

  #onToggle() {
    const next = !this.open;
    this.open = next;
    this.dispatchEvent(
      new CustomEvent('gtb-toggle', {
        detail: { open: next },
        bubbles: true,
        composed: true,
      }),
    );
  }

  render() {
    return html`
      <div class="collapsible-section${this.open ? ' is-open' : ''}">
        <button
          type="button"
          class="collapsible-toggle"
          aria-expanded=${String(Boolean(this.open))}
          data-testid=${this.toggleTestId || nothing}
          @click=${this.#onToggle}
        >
          <span class="section-kicker">${this.label}</span>
          <span class="collapsible-toggle-meta">
            ${
              this.summary
                ? html`
                  <span
                    class="collapsible-summary${this.summaryAccent ? ' is-accent' : ''}"
                    data-testid=${this.summaryTestId || nothing}
                  >
                    ${this.summary}
                  </span>
                `
                : nothing
            }
            ${renderChevronIcon(!this.open)}
          </span>
        </button>
        ${
          this.open
            ? html`
              <div class="collapsible-body" data-testid=${this.bodyTestId || nothing}>
                ${this.body ?? nothing}
              </div>
            `
            : nothing
        }
      </div>
    `;
  }
}

if (!customElements.get('gtb-collapsible-section')) {
  customElements.define('gtb-collapsible-section', GtbCollapsibleSection);
}
