use async_trait::async_trait;
use dsh_fs_fs::units::u113a::tool_facade::{Tool, ToolContext, ToolError, ToolSchema};
use serde_json::Value;
use std::{
    fmt,
    marker::PhantomData,
    sync::{Arc, Mutex},
};

pub trait Capability {
    const NAME: &'static str;
}

pub struct ProviderName<C>(String, PhantomData<fn() -> C>);

impl<C> ProviderName<C> {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into(), PhantomData)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<C> Clone for ProviderName<C> {
    fn clone(&self) -> Self {
        Self::new(self.0.clone())
    }
}

pub struct Registry<C>(Arc<Mutex<Option<ProviderName<C>>>>);

impl<C> Default for Registry<C> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }
}

impl<C: Capability> Registry<C> {
    pub fn provider_name(&self) -> Option<ProviderName<C>> {
        self.0.lock().expect("provider slot poisoned").clone()
    }

    pub fn register(&self, name: ProviderName<C>) -> Result<Registration<C>, AlreadyRegistered> {
        let mut slot = self.0.lock().expect("provider slot poisoned");
        if let Some(active) = slot.as_ref() {
            return Err(AlreadyRegistered {
                capability: C::NAME,
                active: active.0.clone(),
            });
        }
        *slot = Some(name);
        Ok(Registration(Arc::clone(&self.0)))
    }
}

#[derive(Debug)]
pub struct AlreadyRegistered {
    capability: &'static str,
    active: String,
}

impl fmt::Display for AlreadyRegistered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} provider \"{}\" is already registered",
            self.capability, self.active
        )
    }
}

impl std::error::Error for AlreadyRegistered {}

#[must_use = "keep the registration until the provider has finished teardown"]
pub struct Registration<C>(Arc<Mutex<Option<ProviderName<C>>>>);

impl<C> Drop for Registration<C> {
    fn drop(&mut self) {
        self.0.lock().expect("provider slot poisoned").take();
    }
}

#[async_trait]
pub trait Driver: Send + Sync {
    /// Return only after work owned by this call has settled, including cancellation.
    async fn execute(
        &self,
        name: &str,
        input: Value,
        context: &ToolContext,
    ) -> Result<Value, ToolError>;
    fn present_call(&self, name: &str, input: &Value) -> Option<Value>;
    fn present_result(&self, name: &str, result: &Value) -> Option<Value>;
}

pub struct DriverTool {
    schema: ToolSchema,
    output_schema: Value,
    input: jsonschema::Validator,
    output: jsonschema::Validator,
    driver: Arc<dyn Driver>,
}

impl DriverTool {
    pub fn new(
        schema: ToolSchema,
        output_schema: Value,
        driver: Arc<dyn Driver>,
    ) -> Result<Self, ToolError> {
        let compile = |value: &Value| {
            jsonschema::validator_for(value).map_err(|error| {
                ToolError::new(
                    "ToolSchemaError",
                    "INVALID_TOOL_SCHEMA",
                    format!("Tool \"{}\": {error}", schema.name),
                )
            })
        };
        let input = compile(&Value::Object(schema.parameters.clone()))?;
        let output = compile(&output_schema)?;
        Ok(Self {
            schema,
            output_schema,
            input,
            output,
            driver,
        })
    }

    pub fn present_call(&self, input: &Value) -> Option<Value> {
        self.driver.present_call(&self.schema.name, input)
    }

    pub fn present_result(&self, result: &Value) -> Option<Value> {
        self.driver.present_result(&self.schema.name, result)
    }
}

#[async_trait]
impl Tool for DriverTool {
    fn schema(&self) -> ToolSchema {
        self.schema.clone()
    }

    fn output_schema(&self) -> Value {
        self.output_schema.clone()
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        self.input
            .validate(&input)
            .map_err(|error| ToolError::invalid_args(error.to_string()))?;
        let result = self.driver.execute(&self.schema.name, input, context).await;
        context.check_cancelled()?;
        let result = result?;
        self.output.validate(&result).map_err(|error| {
            ToolError::new("ToolResultError", "INVALID_TOOL_RESULT", error.to_string())
        })?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
