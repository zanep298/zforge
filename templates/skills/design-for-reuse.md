# Skill: design-for-reuse

## Purpose

Look at what exists before adding anything, and build the new thing so the
next case of the same kind needs a value, not another copy of the code. One
implementation serves every case; what differs between cases is data.

## When to Use

- Before adding a function, type, table, endpoint, config key or module
- When a task is about one case of a kind the project already has others of
  (another type, channel, provider, role, status…)
- When designing a solution or breaking it into tasks
- When reviewing whether new code repeats something that was already there

## Procedure

1. **Look for siblings first.** Search for what already does the same or
   nearly the same: the module you change, the modules beside it that handle
   other cases of the same kind, and the project's shared packages. Use the
   code index when you have one, then read the code.
2. **Split what is the same from what differs.** Write down, for the new
   thing and its siblings, the steps they share and the points where they
   differ.
3. **Choose, in this order:**
   - It exists: call it.
   - It nearly exists: extend it — a parameter, an option, a field, one more
     value of a type it already switches on — and keep its present callers
     working. Do not write a second copy beside it.
   - Two or more places would now hold the same logic: put it in one place
     and have each of them call it.
   - Nothing like it exists: write the simplest thing for this case alone.
4. **Express a difference as data, not as another code path.** A config
   field, a table row, a column, an enabled flag, a function argument — not
   a new type with its own handler, and not an interface with one
   implementation per case. Turning a behavior on for another case should be
   a change of data.
5. **Name it for what it does**, not for the case that needed it first:
   `checkLimit`, not `checkReferralLimit`, when every campaign type can have
   a limit.
6. **Test the result with one question:** what would the next case need? A
   value, a row or a config entry is right. Another copy of the code is not.

## Example

Before — the second type copied the first:

```go
func (s *Service) checkReferralLimit(ctx context.Context, c *Campaign, userID string) error {
    n, err := s.repo.CountReferralRewards(ctx, c.ID, userID)
    if err != nil {
        return err
    }
    if n >= c.ReferralMaxRewards {
        return ErrLimitReached
    }
    return nil
}

func (s *Service) checkChallengeLimit(ctx context.Context, c *Campaign, userID string) error {
    n, err := s.repo.CountChallengeRewards(ctx, c.ID, userID)
    // … the same steps again
}
```

After — one implementation, the difference is data on the campaign:

```go
// RewardLimit applies to any campaign type; Enabled turns it on per campaign.
type RewardLimit struct {
    Enabled bool
    Max     int
}

func (s *Service) checkLimit(ctx context.Context, c *Campaign, userID string) error {
    if !c.RewardLimit.Enabled {
        return nil
    }
    n, err := s.repo.CountRewards(ctx, c.ID, userID)
    if err != nil {
        return err
    }
    if n >= c.RewardLimit.Max {
        return ErrLimitReached
    }
    return nil
}
```

A new campaign type gets the limit by setting `RewardLimit`; no code is added.

## Checklist

- [ ] Searched for existing code that already does nearly the same, and can
      name what was found (`path:line`) or say that nothing was
- [ ] Nothing new stands beside existing code that differs from it only in a
      value, a type name or a table name
- [ ] What differs between cases is a parameter, field, row or flag
- [ ] No interface was added to join two pieces of code that have one
      implementation each
- [ ] Names say what the code does, not which case asked for it
- [ ] Existing callers of anything extended behave as before, and their tests
      still pass
- [ ] The summary names what was reused or extended

## Constraints

- Generalize over cases that exist — in the code now or in what was agreed.
  Do not invent a case nobody asked for.
- Things that look alike but change for different reasons stay separate; say
  why in one line.
- Extending existing code so the task can reuse it is part of the task. When
  what was agreed forbids touching that code ("Must not change", a binding
  decision), do not copy it instead: say so — in a run, as a change request.
- The project's directions (`DIR-nnn`) come first of all, then its
  conventions and accepted decisions: where they keep cases apart, follow
  them and name the item. A direction wins over existing code that does it
  another way.

## Do Not Do

- Do not copy a function, handler, query or table and change the names
- Do not add a layer (interface, wrapper, adapter) where a parameter does
- Do not create a shared package for a single caller
- Do not rewrite working code only to make it more general than this task needs
