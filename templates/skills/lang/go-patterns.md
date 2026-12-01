# Skill: go-patterns

> General checklist. The project's own conventions — its accepted `conventions.md`
> and `rules.md` (a run's prompt shows the ones that apply) — and the nearest
> existing code in the module you change override it. Follow it only where the
> project is silent; never restructure code to match it.

## Purpose
Idiomatic Go — error handling, interfaces, composition and package
organization — for where the project's conventions and nearby code are silent.

## Error Handling

- Return `error` as the last return value — never ignore it
- Wrap errors with context using `fmt.Errorf("doing X: %w", err)`
- Define sentinel errors with `errors.New` for cases callers need to check
- Use `errors.Is` / `errors.As` for matching — never string comparison

```go
// define
var ErrNotFound = errors.New("not found")

// wrap with context
func (s *OrderService) Get(id int64) (*Order, error) {
    o, err := s.repo.FindByID(id)
    if err != nil {
        return nil, fmt.Errorf("get order %d: %w", id, err)
    }
    return o, nil
}

// check
if errors.Is(err, ErrNotFound) { ... }
```

## Interfaces

- Depend on the concrete type by default. Add an interface only when two
  implementations exist now, or at an outside boundary (another service, a
  queue, the clock) the project already puts behind one
- Never add an interface only to join two layers, or only so a test can
  fake a type that has one implementation — test it the way the project's
  existing tests do
- When one is needed: define it where it is used, keep it to one or two
  methods, and return concrete types
- Cases that differ in values share one implementation — a parameter, a
  field, a config entry — not one interface implementation each

```go
// default — one implementation, used directly
type OrderService struct {
    repo *OrderRepository
}

// an interface where it earns its place: an outside boundary, defined by
// the code that uses it
type PaymentGateway interface {
    Charge(ctx context.Context, orderID int64, amount Money) error
}
```

## Struct Design

- Use constructor functions (`NewOrderService`) — not bare struct literals in calling code
- Validate inputs in the constructor, not scattered across methods
- Unexport fields by default — expose behaviour through methods

```go
func NewOrderService(repo *OrderRepository) (*OrderService, error) {
    if repo == nil {
        return nil, errors.New("repo is required")
    }
    return &OrderService{repo: repo}, nil
}
```

## Package Organization

- Organize by feature: `internal/orders/`, `internal/auth/`
- `internal/` for packages that must not be imported outside the module
- Code two or more features use lives once, in the shared package the
  project already has for it (`pkg/…`, `internal/common/…`) — look there
  before writing a helper, and add to it instead of copying between features
- A new shared package is named for what it holds (`pagination`, `apperror`),
  not `util` or `helpers`; do not create one for a single caller

## Context

- Accept `context.Context` as the first parameter on any function that does I/O
- Never store a context in a struct — pass it per call
- Respect cancellation: check `ctx.Err()` in loops and before expensive operations

## Do Not Do

- No naked `_` on error returns — always handle or explicitly document the ignore
- No `interface{}` / `any` when a concrete type or typed interface works
- No global mutable state
- No `init()` functions for anything other than registration patterns
