import { LitElement, html, nothing } from 'lit';
import { renderChevronIcon } from './icons.js';

/**
 * Light DOM floating glass card emitting `gtb-toggle` (`CustomEvent<{ collapsed: boolean }>`).
 */
export class GtbFloatingCard extends LitElement {
  static properties = {
    heading: { type: String },
    count: { type: String },
    cardLabel: { type: String, attribute: 'card-label' },
    collapsed: { type: Boolean, reflect: true },
    collapsible: { type: Boolean },
    collapseTestId: { type: String, attribute: 'collapse-test-id' },
    collapseLabel: { type: String, attribute: 'collapse-label' },
    headerClass: { type: String, attribute: 'header-class' },
    headerContent: { attribute: false },
    headerActions: { attribute: false },
    body: { attribute: false },
  };

  createRenderRoot() {
    return this;
  }

  constructor() {
    super();
    this.heading = '';
    /** @type {string | number | null} */
    this.count = null;
    this.cardLabel = '';
    this.collapsed = false;
    this.collapsible = false;
    this.collapseTestId = '';
    this.collapseLabel = '';
    this.headerClass = '';
    /** @type {import('lit').TemplateResult | string | null} */
    this.headerContent = null;
    /** @type {import('lit').TemplateResult | string | null} */
    this.headerActions = null;
    /** @type {import('lit').TemplateResult | string | null} */
    this.body = null;
  }

  #onToggle() {
    const next = !this.collapsed;
    this.collapsed = next;
    this.dispatchEvent(
      new CustomEvent('gtb-toggle', {
        detail: { collapsed: next },
        bubbles: true,
        composed: true,
      }),
    );
  }

  render() {
    const hasCount = this.count !== null && this.count !== undefined && String(this.count) !== '';
    const hasActions = this.headerActions != null || this.collapsible;
    const toggleLabel =
      this.collapseLabel ||
      (this.collapsed ? `Expand ${this.heading || 'card'}` : `Collapse ${this.heading || 'card'}`);
    const headClass = `glass-card-head${this.headerClass ? ` ${this.headerClass}` : ''}`;

    return html`
      <section
        class="glass-card${this.collapsed ? ' is-collapsed' : ''}"
        aria-label=${this.cardLabel || this.heading || nothing}
      >
        <header class=${headClass}>
          ${
            this.headerContent != null
              ? this.headerContent
              : html`
                <div class="glass-card-title-group">
                  ${this.heading ? html`<h2 class="glass-card-heading">${this.heading}</h2>` : nothing}
                  ${hasCount ? html`<span class="glass-card-count">${this.count}</span>` : nothing}
                </div>
              `
          }
          ${
            hasActions
              ? html`
                <div class="glass-card-actions">
                  ${this.headerActions ?? nothing}
                  ${
                    this.collapsible
                      ? html`
                        <button
                          type="button"
                          class="icon-btn is-sm is-outlined"
                          aria-expanded=${String(!this.collapsed)}
                          aria-label=${toggleLabel}
                          title=${toggleLabel}
                          data-testid=${this.collapseTestId || nothing}
                          @click=${this.#onToggle}
                        >
                          ${renderChevronIcon(this.collapsed)}
                        </button>
                      `
                      : nothing
                  }
                </div>
              `
              : nothing
          }
        </header>
        <div class="glass-card-body">${this.body ?? nothing}</div>
      </section>
    `;
  }
}

if (!customElements.get('gtb-floating-card')) {
  customElements.define('gtb-floating-card', GtbFloatingCard);
}
