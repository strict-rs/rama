use super::{
    Method, NonEmptySmallVec, PathMatchPolicy, PathRouter, Request, RouterError, Service,
    UriParams, compile_pattern_with_policy,
};

/// A request with the captures from its selected full-path route.
#[derive(Debug)]
pub struct MatchedRequest<B> {
    /// Original message, including the concrete body.
    pub request: Request<B>,
    /// Captures in the route's raw or decoded spelling.
    pub params: UriParams,
}

/// Full-path routing for a concrete handler type. The handler may itself be
/// an enum of services. Only explicitly registered methods are dispatched.
#[derive(Debug, Clone)]
pub struct RouteTable<H> {
    routes: PathRouter<Vec<(Method, H)>>,
    policy: PathMatchPolicy,
}

impl<H> RouteTable<H> {
    /// Choose how to compare paths and capture parameter values.
    pub fn new(policy: PathMatchPolicy) -> Self {
        Self {
            routes: PathRouter::new(),
            policy,
        }
    }

    /// Register an endpoint. The first registration for a path and method wins.
    #[must_use]
    pub fn with_route(mut self, path: &str, method: Method, handler: H) -> Self {
        let pattern = compile_pattern_with_policy(path, self.policy);
        Self::register(
            self.routes.get_or_insert_full_with(pattern, Vec::new),
            method,
            handler,
        );
        self
    }

    /// Append another table while retaining the original matching policies.
    #[must_use]
    pub fn merge(mut self, other: Self) -> Self {
        for (pattern, methods) in other.routes.into_full_routes() {
            let registered = self.routes.get_or_insert_full_with(pattern, Vec::new);
            for (method, handler) in methods {
                Self::register(registered, method, handler);
            }
        }
        self
    }

    fn register(methods: &mut Vec<(Method, H)>, method: Method, handler: H) {
        if !methods.iter().any(|(registered, _)| *registered == method) {
            methods.push((method, handler));
        }
    }

    /// Select the most specific path before checking its methods. A miss
    /// returns the original request so the caller can apply its own fallback.
    ///
    /// # Errors
    /// Returns the unmatched request with its path or method rejection.
    pub fn resolve<B>(
        &self,
        request: Request<B>,
    ) -> Result<(&H, MatchedRequest<B>), (RouterError, Request<B>)> {
        let Some((methods, params)) = self
            .routes
            .match_full(request.uri().path_ref_or_root())
            .map(|matched| {
                let (methods, _, captures) = matched.into_parts();
                (methods, UriParams::from_captures(&captures))
            })
        else {
            return Err((RouterError::NotFound, request));
        };
        if let Some((_, handler)) = methods
            .iter()
            .find(|(method, _)| method == request.method())
        {
            return Ok((handler, MatchedRequest { request, params }));
        }
        let allowed = NonEmptySmallVec::collect(methods.iter().map(|(method, _)| method.clone()));
        let error = allowed.map_or(RouterError::NotFound, |methods| {
            RouterError::MethodNotAllowed(Box::new(methods))
        });
        Err((error, request))
    }
}

impl<B, H> Service<Request<B>> for RouteTable<H>
where
    B: Send + 'static,
    H: Service<MatchedRequest<B>, Error: From<RouterError>>,
{
    type Output = H::Output;
    type Error = H::Error;

    async fn serve(&self, request: Request<B>) -> Result<Self::Output, Self::Error> {
        let (handler, matched) = self.resolve(request).map_err(|(error, _)| error)?;
        handler.serve(matched).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_path_owns_method_rejection_and_captures_follow_route_policy()
    -> Result<(), (RouterError, Request<u32>)> {
        let table = RouteTable::new(PathMatchPolicy::default())
            .with_route("/items/new", Method::POST, 1)
            .merge(RouteTable::new(PathMatchPolicy::STRICT).with_route(
                "/items/{id}",
                Method::GET,
                2,
            ));
        let mut req = Request::new(42);
        *req.uri_mut() = rama_net::uri::Uri::from_static("/items/new");
        let mut req = match table.resolve(req) {
            Err((RouterError::MethodNotAllowed(allowed), request))
                if allowed.iter().eq([&Method::POST]) =>
            {
                request
            }
            Err(other) => return Err(other),
            Ok((_, matched)) => return Err((RouterError::Internal, matched.request)),
        };
        *req.uri_mut() = rama_net::uri::Uri::from_static("/items/a%2Fb");
        let (handler, matched) = table.resolve(req)?;
        if *handler == 2
            && *matched.request.body() == 42
            && matched.params.get("id") == Some("a%2Fb")
        {
            Ok(())
        } else {
            Err((RouterError::Internal, matched.request))
        }
    }
}
