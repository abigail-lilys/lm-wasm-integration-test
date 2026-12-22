from pathlib import Path
import shutil
from datetime import datetime

path = Path("src/vm_eval.rs")
src = path.read_text()

backup = path.with_name(
    path.name + ".before_mixed_numeric_" +
    datetime.now().strftime("%Y%m%d_%H%M%S")
)
shutil.copy2(path, backup)
print("BACKUP:", backup)

replacements = [
    (
        '''            Some(OpeDataType::Plus) => {
                self.binary_numeric(entry.type_id, &operands, |a, b| a.checked_add(b))
            }
''',
        '''            Some(OpeDataType::Plus) => self.binary_arithmetic(
                entry.type_id,
                &operands,
                |a, b| a.checked_add(b),
                |a, b| a + b,
            ),
'''
    ),
    (
        '''            Some(OpeDataType::Minus) => {
                self.binary_numeric(entry.type_id, &operands, |a, b| a.checked_sub(b))
            }
''',
        '''            Some(OpeDataType::Minus) => self.binary_arithmetic(
                entry.type_id,
                &operands,
                |a, b| a.checked_sub(b),
                |a, b| a - b,
            ),
'''
    ),
    (
        '''            Some(OpeDataType::Mul) => {
                self.binary_numeric(entry.type_id, &operands, |a, b| a.checked_mul(b))
            }
''',
        '''            Some(OpeDataType::Mul) => self.binary_arithmetic(
                entry.type_id,
                &operands,
                |a, b| a.checked_mul(b),
                |a, b| a * b,
            ),
'''
    ),
]

for old, new in replacements:
    count = src.count(old)
    if count != 1:
        raise SystemExit(
            f"ERROR: expected one occurrence, found {count}:\n{old}"
        )
    src = src.replace(old, new, 1)

old_helper = '''    fn binary_numeric(
        &self,
        operator: u8,
        operands: &[EvalValue],
        op: impl FnOnce(i64, i64) -> Option<i64>,
    ) -> Result<EvalValue, EvalError> {
        require_count(operator, operands, 2, "exactly two")?;
        let a = operands[0].as_int()?;
        let b = operands[1].as_int()?;
        Ok(EvalValue::Int(op(a, b).ok_or(EvalError::IntegerOverflow)?))
    }
'''

new_helper = '''    fn binary_arithmetic(
        &self,
        operator: u8,
        operands: &[EvalValue],
        int_op: impl FnOnce(i64, i64) -> Option<i64>,
        float_op: impl FnOnce(f64, f64) -> f64,
    ) -> Result<EvalValue, EvalError> {
        require_count(operator, operands, 2, "exactly two")?;

        // Preserve exact integer arithmetic whenever both operands are Int.
        if let (EvalValue::Int(a), EvalValue::Int(b)) =
            (&operands[0], &operands[1])
        {
            return Ok(EvalValue::Int(
                int_op(*a, *b).ok_or(EvalError::IntegerOverflow)?,
            ));
        }

        // LiveMaker division produces Float. Subsequent arithmetic must
        // therefore support mixed Int/Float operands instead of rejecting
        // the Float as a type mismatch.
        let a = number_as_f64(&operands[0])?;
        let b = number_as_f64(&operands[1])?;

        Ok(EvalValue::Float(float_op(a, b)))
    }
'''

count = src.count(old_helper)
if count != 1:
    raise SystemExit(
        f"ERROR: expected one binary_numeric helper, found {count}"
    )

src = src.replace(old_helper, new_helper, 1)

path.write_text(src)
print("PATCHED: Plus / Minus / Mul mixed numeric arithmetic")
print("PATCHED: binary_arithmetic()")
print("DONE")
