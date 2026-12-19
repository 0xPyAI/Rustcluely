// Masks product names in accessible attributes while Stealth Evasion is on.
// Window titles are neutralized natively; this helper covers names that UI
// Automation clients read from the web content (document title, alt text,
// tooltips and aria labels). Visible page text is left unchanged.

const hasProductName = /rustcluely|0xpyai/i;
const productNamePattern = /rustcluely|0xpyai/gi;
const neutralName = 'Assistant';
const maskedAttributes = ['alt', 'title', 'aria-label', 'aria-description'] as const;
type MaskedAttribute = (typeof maskedAttributes)[number];

const originals = new WeakMap<Element, Map<MaskedAttribute, string>>();
let observer: MutationObserver | null = null;

function maskElement(element: Element): void {
  for (const attribute of maskedAttributes) {
    const value = element.getAttribute(attribute);
    if (!value || !hasProductName.test(value)) continue;
    let saved = originals.get(element);
    if (!saved) {
      saved = new Map();
      originals.set(element, saved);
    }
    if (!saved.has(attribute)) saved.set(attribute, value);
    element.setAttribute(attribute, value.replace(productNamePattern, neutralName));
  }
}

export function maskProductAttributes(root: ParentNode): void {
  if (root instanceof Element) maskElement(root);
  for (const element of root.querySelectorAll('*')) maskElement(element);
}

export function restoreProductAttributes(root: ParentNode): void {
  const elements: Element[] = [];
  if (root instanceof Element) elements.push(root);
  elements.push(...root.querySelectorAll('*'));
  for (const element of elements) {
    const saved = originals.get(element);
    if (!saved) continue;
    for (const [attribute, value] of saved) element.setAttribute(attribute, value);
    originals.delete(element);
  }
}

export function setProductMask(enabled: boolean): void {
  if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') return;
  if (enabled) {
    maskProductAttributes(document);
    if (!observer) {
      observer = new MutationObserver((mutations) => {
        for (const mutation of mutations) {
          if (mutation.type === 'attributes' && mutation.target instanceof Element) {
            maskElement(mutation.target);
          } else if (mutation.type === 'childList') {
            for (const node of mutation.addedNodes) {
              if (node instanceof Element) maskProductAttributes(node);
            }
          }
        }
      });
      observer.observe(document.documentElement, {
        subtree: true,
        childList: true,
        attributes: true,
        attributeFilter: [...maskedAttributes],
      });
    }
    return;
  }
  observer?.disconnect();
  observer = null;
  restoreProductAttributes(document);
}
