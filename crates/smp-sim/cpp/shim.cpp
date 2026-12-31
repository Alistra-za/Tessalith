// Bullet's world as the plugin runs it, behind a C interface. The overrides follow hdtSMP64 (GPL-3.0), branch dev,
// commit 30e86530e, src/hdtSkinnedMesh/hdtSkinnedMeshWorld.cpp, without threads. Collision is the plugin's own code,
// in vendor/fsmp.
#include "hdtDispatcher.h"
#include "LinearMath/btCpuFeatureUtility.h"
#include "hdtSkinnedMeshAlgorithm.h"
#include "hdtSkinnedMeshShape.h"
#include "hdtStiffSpringConstraint.h"

#include <BulletDynamics/ConstraintSolver/btConeTwistConstraint.h>
#include <BulletDynamics/ConstraintSolver/btGeneric6DofSpring2Constraint.h>
#include <BulletDynamics/Dynamics/btDiscreteDynamicsWorldMt.h>
#include <BulletDynamics/Dynamics/btSimulationIslandManagerMt.h>
#include <btBulletCollisionCommon.h>
#include <btBulletDynamicsCommon.h>

#include <algorithm>
#include <cmath>
#include <cstring>
#include <memory>
#include <numeric>
#include <vector>

extern bool gDisableDeactivation;

extern "C" {
// Laid out as in src/system.rs.
struct SmFrame { float pos[3], rot[4]; };
struct SmBody { int kinematic; float inv_mass, inv_inertia[3], linear_damping, angular_damping, angular_factor[3]; };
struct SmState { float pos[3], rot[4], lin[3], ang[3], ilin[3], iang[3], force[3], torque[3]; };
struct SmAxis {
	float lower, upper, bounce, stop_erp, stop_cfm, motor_erp, motor_cfm, stiffness, damping, equilibrium;
	float nh_stiffness, nh_damping, servo_target, target_velocity, max_motor_force;
	int spring, stiffness_limited, damping_limited, motor, servo;
};
struct SmJoint { int a, b, enabled; SmFrame frame_a, frame_b; SmAxis axes[6]; };
struct SmSpring { int a, b, enabled; float shortest, longest, rest, stiffness, damping; int corrective, hard, rounds; };
struct SmCone { int a, b, enabled; SmFrame frame_a, frame_b; float swing1, swing2, twist, softness, bias, relaxation, damping; };
// What touching needs to know of a body. `middle`: from its node to its centre of mass, with the size in it.
struct SmTouch { float friction, restitution, rolling_friction, margin, scale; SmFrame middle; };
struct SmSkinBone { int body; float pos[3], rot[4], scale, centre[3], radius, threshold; };
struct SmPoint { float pos[3], weight[4]; unsigned bone[4]; };
struct SmMesh {
	int system, shared, disabled, per_triangle, posed;
	float margin, penetration;
	int bones, points, triangles, can_bones, no_bones;
	const SmSkinBone* bone;
	const SmPoint* point;
	const unsigned* triangle;
	const int *can_bone, *no_bone;
	const char *tags, *can_tags, *no_tags;
};
struct SmContact { int a, b; float on_a[3], on_b[3], normal[3], distance, friction; };
struct SmSolver {
	int iterations, split_impulse, mode;
	float tau, damping, friction, restitution, erp, erp2, global_cfm, warmstarting, linear_slop, max_error_reduction, sor;
	float split_impulse_turn_erp, residual_threshold, split_threshold, restitution_velocity_threshold;
};
}

namespace {
btVector3 vec(const float* v) { return btVector3(v[0], v[1], v[2]); }
btTransform frame(const float* pos, const float* rot) { return btTransform(btQuaternion(rot[0], rot[1], rot[2], rot[3]), vec(pos)); }
void put(float* to, const btVector3& v) { to[0] = v.x(); to[1] = v.y(); to[2] = v.z(); }

// A body with the node it moves. The node's place is only read by collision.
struct Bone : hdt::SkinnedMeshBone {
	using SkinnedMeshBone::SkinnedMeshBone;
	void readTransform(float) override {}
	void writeTransform() override {}
};

struct Spring : hdt::StiffSpringConstraint {
	using StiffSpringConstraint::StiffSpringConstraint;
	void remember(float diff) { m_oldDiff = diff; }
};

// `SkyrimBody` for one actor.
struct Mesh : hdt::SkinnedMeshBody {
	int system = 0, shared = 0;
	bool disabled = false;
	// Its vertices are given from outside, as a recording has them, instead of following its bones.
	bool posed = false;

	bool canCollideWith(const SkinnedMeshBody* o) const override {
		const auto* m = static_cast<const Mesh*>(o);
		if (disabled || m->disabled)
			return false;
		enum { PUBLIC, INTERNAL, EXTERNAL, PRIVATE };
		if (shared == EXTERNAL || (shared == PRIVATE && system != m->system))
			return false;
		return SkinnedMeshBody::canCollideWith(o);
	}
	void internalUpdate() override {
		if (disabled)
			return;
		if (!posed)
			return SkinnedMeshBody::internalUpdate();
		m_shape->internalUpdate();
		m_bulletShape.m_aabb = m_shape->m_tree.aabbAll;
	}
};

class World : public btDiscreteDynamicsWorldMt {
public:
	World(btDispatcher* d, btBroadphaseInterface* b, btConstraintSolverPoolMt* s, btCollisionConfiguration* c) :
		btDiscreteDynamicsWorldMt(d, b, s, nullptr, c) {}
	void one(float dt) { internalSingleStepSimulation(dt); }

	std::vector<std::unique_ptr<Bone>> bones;
	std::vector<std::unique_ptr<Mesh>> meshes;
	// Contacts of the last step; or, with `given`, those of the coming one.
	std::vector<SmContact> contacts;
	bool given = false;

protected:
	void performDiscreteCollisionDetection() override {
		if (given)
			return put_contacts();
		if (meshes.empty())
			return;
		for (auto& b : bones) b->internalUpdate();
		for (auto& m : meshes) {
			if (m->posed)
				m->internalUpdate();
			else
				m->updateBoundingSphereAabb();
		}
		for (int i = 0; i < m_collisionObjects.size(); i++) {
			btCollisionObject* o = m_collisionObjects[i];
			btBroadphaseProxy* proxy = o->getBroadphaseHandle();
			if (proxy->m_collisionFilterGroup == 0 && proxy->m_collisionFilterMask == 0)
				continue;
			btVector3 low, high;
			o->getCollisionShape()->getAabb(o->getWorldTransform(), low, high);
			m_broadphasePairCache->setAabb(proxy, low, high, m_dispatcher1);
		}
		m_broadphasePairCache->calculateOverlappingPairs(m_dispatcher1);
		m_dispatcher1->dispatchAllCollisionPairs(m_broadphasePairCache->getOverlappingPairCache(), getDispatchInfo(), m_dispatcher1);
	}

	// As the end of `SkinnedMeshAlgorithm::MergeBuffer::apply`.
	void put_contacts() {
		for (const SmContact& c : contacts) {
			btRigidBody &a = bones[c.a]->m_rig, &b = bones[c.b]->m_rig;
			btManifoldPoint p(a.getWorldTransform().invXform(vec(c.on_a)), b.getWorldTransform().invXform(vec(c.on_b)), vec(c.normal), c.distance);
			p.m_positionWorldOnA = vec(c.on_a);
			p.m_positionWorldOnB = vec(c.on_b);
			p.m_combinedFriction = c.friction;
			p.m_combinedRestitution = a.getRestitution() * b.getRestitution();
			p.m_combinedRollingFriction = a.getRollingFriction() * b.getRollingFriction();
			m_dispatcher1->getNewManifold(&a, &b)->addManifoldPoint(p);
		}
	}

	// As `TraceRecorder::recordContacts`.
	void take_contacts() {
		contacts.clear();
		for (int i = 0; i < m_dispatcher1->getNumManifolds(); ++i) {
			const btPersistentManifold* m = m_dispatcher1->getManifoldByIndexInternal(i);
			for (int j = 0; j < m->getNumContacts(); ++j) {
				const btManifoldPoint& p = m->getContactPoint(j);
				SmContact c{ m->getBody0()->getUserIndex(), m->getBody1()->getUserIndex() };
				put(c.on_a, p.m_positionWorldOnA);
				put(c.on_b, p.m_positionWorldOnB);
				put(c.normal, p.m_normalWorldOnB);
				c.distance = p.getDistance();
				c.friction = p.m_combinedFriction;
				contacts.push_back(c);
			}
		}
	}

	void predictUnconstraintMotion(btScalar dt) override {
		for (int i = 0; i < m_nonStaticRigidBodies.size(); ++i) {
			btRigidBody* body = m_nonStaticRigidBodies[i];
			if (!body->isStaticOrKinematicObject())
				body->applyDamping(dt);
			body->predictIntegratedTransform(dt, body->getInterpolationWorldTransform());
		}
	}

	void integrateTransforms(btScalar dt) override {
		for (int i = 0; i < m_collisionObjects.size(); ++i) {
			auto body = m_collisionObjects[i];
			if (body->isKinematicObject()) {
				btTransformUtil::integrateTransform(body->getWorldTransform(), body->getInterpolationLinearVelocity(),
					body->getInterpolationAngularVelocity(), dt, body->getInterpolationWorldTransform());
				body->setWorldTransform(body->getInterpolationWorldTransform());
			}
		}
		const btVector3 low(-1e+9f, -1e+9f, -1e+9f), high(1e+9f, 1e+9f, 1e+9f);
		for (int i = 0; i < m_nonStaticRigidBodies.size(); i++) {
			btRigidBody* body = m_nonStaticRigidBodies[i];
			auto lv = body->getLinearVelocity();
			lv.setMax(low);
			lv.setMin(high);
			body->setLinearVelocity(lv);
			auto av = body->getAngularVelocity();
			av.setMax(low);
			av.setMin(high);
			body->setAngularVelocity(av);
		}
		btDiscreteDynamicsWorldMt::integrateTransforms(dt);
	}

	void calculateSimulationIslands() override {
		getSimulationIslandManager()->updateActivationState(getCollisionWorld(), getCollisionWorld()->getDispatcher());
		auto& sets = getSimulationIslandManager()->getUnionFind();
		for (int i = 0; i < m_constraints.size(); i++) {
			btTypedConstraint* c = m_constraints[i];
			if (!c->isEnabled())
				continue;
			const btRigidBody &a = c->getRigidBodyA(), &b = c->getRigidBodyB();
			if (!a.isStaticOrKinematicObject() && !b.isStaticOrKinematicObject())
				sets.unite(a.getIslandTag(), b.getIslandTag());
		}
		for (int i = 0; i < m_dispatcher1->getNumManifolds(); i++) {
			const btPersistentManifold* m = m_dispatcher1->getManifoldByIndexInternal(i);
			const btCollisionObject *a = m->getBody0(), *b = m->getBody1();
			if (m->getNumContacts() > 0 && !a->isStaticOrKinematicObject() && !b->isStaticOrKinematicObject())
				sets.unite(a->getIslandTag(), b->getIslandTag());
		}
		getSimulationIslandManager()->storeIslandActivationState(getCollisionWorld());
	}

	void solveConstraints(btContactSolverInfo& info) override {
		if (!m_collisionObjects.size())
			return;
		for (int i = 0; i < m_constraints.size(); i++) {
			btTypedConstraint* c = m_constraints[i];
			if (c->isEnabled() && c->getRigidBodyA().isStaticOrKinematicObject() && c->getRigidBodyB().isStaticOrKinematicObject())
				c->setEnabled(false);
		}
		btDiscreteDynamicsWorldMt::solveConstraints(info);
		take_contacts();
		static_cast<hdt::CollisionDispatcher*>(m_dispatcher1)->clearAllManifold();
	}
};

// The mass whose reciprocal is this inverse mass to the last bit, which is what Bullet keeps.
float mass_of(float inv) {
	if (inv == 0)
		return 0;
	const float m = 1.0f / inv;
	for (float t : { m, std::nextafter(m, 0.0f), std::nextafter(m, INFINITY) })
		if (1.0f / t == inv)
			return t;
	return m;
}
}

struct SmWorld {
	btDefaultCollisionConfiguration config;
	hdt::CollisionDispatcher dispatcher{ &config };
	btDbvtBroadphase broadphase;
	btConstraintSolverPoolMt pool{ 1 };
	World world{ &dispatcher, &broadphase, &pool, &config };
	btEmptyShape shape;
	std::vector<std::unique_ptr<btTypedConstraint>> joints;
	// By joint; null for the other kinds.
	std::vector<Spring*> springs;

	void add(btTypedConstraint* c, Spring* s = nullptr) {
		joints.emplace_back(c);
		springs.push_back(s);
	}

	btRigidBody& rig(int at) const { return world.bones[at]->m_rig; }

	~SmWorld() {
		for (auto& j : joints) world.removeConstraint(j.get());
		for (auto& m : world.meshes) world.removeCollisionObject(m.get());
		for (auto& b : world.bones) world.removeRigidBody(&b->m_rig);
	}
};

extern "C" {
SmWorld* sm_new() {
	// Both count for the whole process, and Bullet takes a scheduler only from the first thread that asks.
	[[maybe_unused]] static const bool once = [] {
		gDisableDeactivation = true;
		btSetTaskScheduler(btGetSequentialTaskScheduler());
		// It keeps its answer without a lock, and picks the solver by it.
		btCpuFeatureUtility::getCpuFeatures();
		return true;
	}();
	return new SmWorld;
}
void sm_free(SmWorld* w) { delete w; }

void sm_set_solver(SmWorld* w, const SmSolver* s) {
	auto& i = w->world.getSolverInfo();
	i.m_numIterations = s->iterations;
	i.m_splitImpulse = s->split_impulse;
	i.m_solverMode = s->mode;
	i.m_tau = s->tau;
	i.m_damping = s->damping;
	i.m_friction = s->friction;
	i.m_restitution = s->restitution;
	i.m_erp = s->erp;
	i.m_erp2 = s->erp2;
	i.m_globalCfm = s->global_cfm;
	i.m_warmstartingFactor = s->warmstarting;
	i.m_linearSlop = s->linear_slop;
	i.m_maxErrorReduction = s->max_error_reduction;
	i.m_sor = s->sor;
	i.m_splitImpulseTurnErp = s->split_impulse_turn_erp;
	i.m_leastSquaresResidualThreshold = s->residual_threshold;
	i.m_splitImpulsePenetrationThreshold = s->split_threshold;
	i.m_restitutionVelocityThreshold = s->restitution_velocity_threshold;
}

void sm_set_body(SmWorld* w, int at, const SmBody* s) {
	btRigidBody& b = w->rig(at);
	b.setMassProps(mass_of(s->inv_mass), btVector3(1, 1, 1));
	b.setInvInertiaDiagLocal(vec(s->inv_inertia));
	b.updateInertiaTensor();
	b.setCollisionFlags(s->kinematic ? btCollisionObject::CF_KINEMATIC_OBJECT : 0);
	b.setDamping(s->linear_damping, s->angular_damping);
	b.setAngularFactor(vec(s->angular_factor));
}

void sm_add_body(SmWorld* w, const SmBody* s) {
	btRigidBody::btRigidBodyConstructionInfo ci(mass_of(s->inv_mass), nullptr, &w->shape, btVector3(1, 1, 1));
	const int at = static_cast<int>(w->world.bones.size());
	w->world.bones.push_back(std::make_unique<Bone>("", ci));
	sm_set_body(w, at, s);
	btRigidBody* b = &w->world.bones.back()->m_rig;
	b->setUserIndex(at);
	b->setActivationState(DISABLE_DEACTIVATION);
	w->world.addRigidBody(b, 0, 0);
}

void sm_set_touch(SmWorld* w, int at, const SmTouch* s) {
	Bone& b = *w->world.bones[at];
	b.m_rig.setFriction(s->friction);
	b.m_rig.setRestitution(s->restitution);
	b.m_rig.setRollingFriction(s->rolling_friction);
	b.m_marginMultipler = s->margin;
	b.m_currentTransform.setScale(s->scale);
	b.m_localToRig = frame(s->middle.pos, s->middle.rot);
	b.m_rigToLocal = b.m_localToRig.inverse();
}

// The bodies it names must be there.
void sm_add_mesh(SmWorld* w, const SmMesh* s) {
	auto own = std::make_unique<Mesh>();
	Mesh& m = *own;
	m.system = s->system;
	m.shared = s->shared;
	m.disabled = s->disabled != 0;
	m.posed = s->posed != 0;
	for (int i = 0; i < s->bones; ++i) {
		const SmSkinBone& b = s->bone[i];
		const hdt::btQsTransform to_bone(btQuaternion(b.rot[0], b.rot[1], b.rot[2], b.rot[3]), vec(b.pos), b.scale);
		const int at = m.addBone(w->world.bones[b.body].get(), to_bone, hdt::BoundingSphere(vec(b.centre), b.radius));
		m.m_skinnedBones[at].weightThreshold = b.threshold;
	}
	m.m_vertices.resize(s->points);
	for (int i = 0; i < s->points; ++i) {
		hdt::Vertex& v = m.m_vertices[i];
		v.m_skinPos = vec(s->point[i].pos);
		std::copy_n(s->point[i].weight, 4, v.m_weight);
		std::copy_n(s->point[i].bone, 4, v.m_boneIdx);
		v.sortWeight();
	}
	// Each word ends in a 1, which no XML file can hold.
	auto words = [](const char* text, auto add) {
		for (const char* end; (end = std::strchr(text, 1)); text = end + 1) add(std::string(text, end).c_str());
	};
	words(s->tags, [&](const char* t) { m.m_tags.push_back(t); });
	words(s->can_tags, [&](const char* t) { m.m_canCollideWithTags.insert(t); });
	words(s->no_tags, [&](const char* t) { m.m_noCollideWithTags.insert(t); });
	for (int i = 0; i < s->can_bones; ++i) m.m_canCollideWithBones.insert(w->world.bones[s->can_bone[i]].get());
	for (int i = 0; i < s->no_bones; ++i) m.m_noCollideWithBones.insert(w->world.bones[s->no_bone[i]].get());
	if (s->per_triangle) {
		auto shape = RE::make_smart<hdt::PerTriangleShape>(&m);
		shape->m_shapeProp.margin = s->margin;
		shape->m_shapeProp.penetration = s->penetration;
		for (int i = 0; i < s->triangles; ++i)
			shape->addTriangle(s->triangle[3 * i], s->triangle[3 * i + 1], s->triangle[3 * i + 2]);
		m.finishBuild();
	} else {
		auto shape = RE::make_smart<hdt::PerVertexShape>(&m);
		shape->m_shapeProp.margin = s->margin;
		shape->autoGen();
		m.finishBuild();
	}
	w->world.addCollisionObject(own.get(), 1, 1);
	w->world.meshes.push_back(std::move(own));
}

void sm_disable_mesh(SmWorld* w, int at, int disabled) { w->world.meshes[at]->disabled = disabled != 0; }
int sm_can_touch(SmWorld* w, int a, int b) { return w->dispatcher.needsCollision(w->world.meshes[a].get(), w->world.meshes[b].get()); }

static void groups(const hdt::ColliderTree& t, const hdt::Collider* first, unsigned* out, int& n) {
	if (t.numCollider) {
		if (out) {
			out[3 * n] = static_cast<unsigned>(t.cbuf - first);
			out[3 * n + 1] = t.numCollider;
			out[3 * n + 2] = t.isKinematic ? 1 : 0;
		}
		++n;
	}
	for (auto& c : t.children) groups(c, first, out, n);
}

// How the plugin's code has arranged a mesh. Points, triangles, points that touch, groups of each. Null: only the counts.
void sm_get_mesh(const SmWorld* w, int at, int* size, SmPoint* points, unsigned* triangles, unsigned* touching, unsigned* triangle_groups,
	unsigned* point_groups) {
	const Mesh& m = *w->world.meshes[at];
	const hdt::PerTriangleShape* t = m.m_shape->asPerTriangleShape();
	const hdt::PerVertexShape* v = m.m_shape->asPerVertexShape();
	size[0] = static_cast<int>(m.m_vertices.size());
	size[1] = t ? static_cast<int>(t->m_colliders.size()) : 0;
	size[2] = static_cast<int>(v->m_colliders.size());
	size[3] = size[4] = 0;
	if (t)
		groups(t->m_tree, t->m_colliders.data(), triangle_groups, size[3]);
	groups(v->m_tree, v->m_colliders.data(), point_groups, size[4]);
	if (!points)
		return;
	for (int i = 0; i < size[0]; ++i) {
		put(points[i].pos, m.m_vertices[i].m_skinPos);
		std::copy_n(m.m_vertices[i].m_weight, 4, points[i].weight);
		std::copy_n(m.m_vertices[i].m_boneIdx, 4, points[i].bone);
	}
	for (int i = 0; i < size[1]; ++i) std::copy_n(t->m_colliders[i].vertices, 3, triangles + 3 * i);
	for (int i = 0; i < size[2]; ++i) touching[i] = v->m_colliders[i].vertex;
}

// Its vertices: place and margin. They are posed in each step.
void sm_get_places(const SmWorld* w, int at, float* out) {
	const auto& p = w->world.meshes[at]->m_vpos;
	std::memcpy(out, p.data(), p.size() * 16);
}
void sm_set_places(SmWorld* w, int at, const float* in) {
	auto& p = w->world.meshes[at]->m_vpos;
	std::memcpy(p.data(), in, p.size() * 16);
}

// The contacts of the coming steps, until `sm_find_contacts`.
void sm_give_contacts(SmWorld* w, const SmContact* c, int count) {
	w->world.contacts.assign(c, c + count);
	w->world.given = true;
}
void sm_find_contacts(SmWorld* w) { w->world.given = false; }
int sm_count_contacts(const SmWorld* w) { return static_cast<int>(w->world.contacts.size()); }
void sm_get_contacts(const SmWorld* w, SmContact* out) { std::copy(w->world.contacts.begin(), w->world.contacts.end(), out); }

void sm_set_joint(SmWorld* w, int at, const SmJoint* s) {
	auto& c = static_cast<btGeneric6DofSpring2Constraint&>(*w->joints[at]);
	c.setFrames(frame(s->frame_a.pos, s->frame_a.rot), frame(s->frame_b.pos, s->frame_b.rot));
	auto& l = *c.getTranslationalLimitMotor();
	for (int i = 0; i < 3; ++i) {
		const SmAxis& a = s->axes[i];
		// Linear stops go through setParam as in the plugin. Without its flag Bullet takes the world's value.
		c.setParam(BT_CONSTRAINT_ERP, a.motor_erp, i);
		c.setParam(BT_CONSTRAINT_CFM, a.motor_cfm, i);
		c.setParam(BT_CONSTRAINT_STOP_ERP, a.stop_erp, i);
		c.setParam(BT_CONSTRAINT_STOP_CFM, a.stop_cfm, i);
		l.m_lowerLimit[i] = a.lower;
		l.m_upperLimit[i] = a.upper;
		l.m_bounce[i] = a.bounce;
		l.m_enableSpring[i] = a.spring != 0;
		l.m_springStiffness[i] = a.stiffness;
		l.m_springStiffnessLimited[i] = a.stiffness_limited != 0;
		l.m_springDamping[i] = a.damping;
		l.m_springDampingLimited[i] = a.damping_limited != 0;
		l.m_equilibriumPoint[i] = a.equilibrium;
		l.m_nonHookeanStiffness[i] = a.nh_stiffness;
		l.m_nonHookeanDamping[i] = a.nh_damping;
		l.m_enableMotor[i] = a.motor != 0;
		l.m_servoMotor[i] = a.servo != 0;
		l.m_servoTarget[i] = a.servo_target;
		l.m_targetVelocity[i] = a.target_velocity;
		l.m_maxMotorForce[i] = a.max_motor_force;

		const SmAxis& r = s->axes[i + 3];
		auto& m = *c.getRotationalLimitMotor(i);
		m.m_loLimit = r.lower;
		m.m_hiLimit = r.upper;
		m.m_bounce = r.bounce;
		m.m_stopERP = r.stop_erp;
		m.m_stopCFM = r.stop_cfm;
		m.m_motorERP = r.motor_erp;
		m.m_motorCFM = r.motor_cfm;
		m.m_enableSpring = r.spring != 0;
		m.m_springStiffness = r.stiffness;
		m.m_springStiffnessLimited = r.stiffness_limited != 0;
		m.m_springDamping = r.damping;
		m.m_springDampingLimited = r.damping_limited != 0;
		m.m_equilibriumPoint = r.equilibrium;
		m.m_nonHookeanStiffness = r.nh_stiffness;
		m.m_nonHookeanDamping = r.nh_damping;
		m.m_enableMotor = r.motor != 0;
		m.m_servoMotor = r.servo != 0;
		m.m_servoTarget = r.servo_target;
		m.m_targetVelocity = r.target_velocity;
		m.m_maxMotorForce = r.max_motor_force;
	}
	c.setEnabled(s->enabled != 0);
}

void sm_add_joint(SmWorld* w, const SmJoint* s) {
	w->add(new btGeneric6DofSpring2Constraint(
		w->rig(s->a), w->rig(s->b), btTransform::getIdentity(), btTransform::getIdentity(), RO_XYZ));
	sm_set_joint(w, static_cast<int>(w->joints.size()) - 1, s);
	w->world.addConstraint(w->joints.back().get(), true);
}

void sm_set_state(SmWorld* w, int at, const SmState* s) {
	btRigidBody& b = w->rig(at);
	const btTransform t = frame(s->pos, s->rot);
	b.setWorldTransform(t);
	b.setInterpolationWorldTransform(t);
	b.updateInertiaTensor();
	b.setLinearVelocity(vec(s->lin));
	b.setAngularVelocity(vec(s->ang));
	b.setInterpolationLinearVelocity(vec(s->ilin));
	b.setInterpolationAngularVelocity(vec(s->iang));
}

// The whole force of the coming step, gravity and wind included. Not scaled by the body's factors: they are in it.
void sm_set_force(SmWorld* w, int at, const float* force, const float* torque) {
	btRigidBody& b = w->rig(at);
	b.clearForces();
	const btVector3 factor = b.getAngularFactor();
	b.setAngularFactor(btVector3(1, 1, 1));
	b.applyCentralForce(vec(force));
	b.applyTorque(vec(torque));
	b.setAngularFactor(factor);
}

// `SkinnedMeshWorld::applyWind`, for one actor in the open. Comes on top of the force that is set, once a frame. `time`:
// how long the wind has blown, this frame included. `factor` and `twist`: by body.
void sm_blow(SmWorld* w, const float* wind, float time, const float* factor, const float* twist) {
	constexpr btScalar kResponseToBodyVelocity = 0.08f;
	constexpr btScalar kGustSpeedPerForce = 7.0f;
	constexpr btScalar kMinGustSpeed = 180.0f;
	constexpr btScalar kMaxGustSpeed = 1200.0f;
	constexpr btScalar kCrosswindTimeScale = 0.004f;
	constexpr btScalar kVerticalPhaseScale = 0.006f;
	constexpr btScalar kPressureCenterOffset = 0.8f;

	const btVector3 speed = vec(wind);
	const btScalar magnitude = speed.length();
	if (btFuzzyZero(magnitude))
		return;
	const btVector3 direction = speed / magnitude;
	const btVector3 up(0.0f, 0.0f, 1.0f);
	btVector3 side = direction.cross(up);
	if (btFuzzyZero(side.length2()))
		side = btVector3(1.0f, 0.0f, 0.0f);
	else
		side.normalize();
	const btScalar gustSpeed = std::clamp(magnitude * kGustSpeedPerForce, kMinGustSpeed, kMaxGustSpeed);

	for (auto& bone : w->world.bones) {
		btRigidBody& body = bone->m_rig;
		const btScalar own = *factor++, turned = *twist++;
		if (body.isStaticOrKinematicObject() || btFuzzyZero(own))
			continue;
		const btVector3 origin = body.getWorldTransform().getOrigin();
		const btScalar advectedTime = time - origin.dot(direction) / gustSpeed - origin.dot(side) * kCrosswindTimeScale;
		const btScalar verticalPhase = origin.getZ() * kVerticalPhaseScale;

		const btScalar longGust = std::sin(advectedTime * 0.55f + verticalPhase * 0.35f);
		const btScalar midGust = std::sin(advectedTime * 1.35f + verticalPhase + longGust * 0.5f);
		const btScalar flutter = std::sin(advectedTime * 4.15f + verticalPhase * 2.2f + midGust);
		const btScalar gustPulse = 0.5f + 0.5f * std::sin(advectedTime * 0.85f + verticalPhase * 0.6f);
		const btScalar gustBurst = gustPulse * gustPulse;
		const btScalar gustScale = std::clamp(0.68f + longGust * 0.18f + midGust * 0.12f + flutter * 0.06f + gustBurst * 0.45f, 0.35f, 1.55f);
		const btScalar relativeScale = std::clamp((speed - body.getLinearVelocity() * kResponseToBodyVelocity).dot(direction) / magnitude, 0.0f, 1.4f);

		const btScalar baseMagnitude = magnitude * own;
		const btScalar sidewaysFlutter = (midGust * 0.13f + flutter * 0.06f + gustBurst * 0.04f) * baseMagnitude;
		const btScalar verticalFlutter = (std::sin(advectedTime * 1.9f + verticalPhase * 1.4f) * 0.018f + flutter * 0.01f) * baseMagnitude;

		const btVector3 force = speed * own * gustScale * relativeScale + side * sidewaysFlutter + up * verticalFlutter;
		const btVector3 pressureOffset = (side * midGust + up * (0.35f + flutter * 0.25f)) * kPressureCenterOffset;
		body.applyForce(force, pressureOffset * turned);
	}
}

void sm_get_state(const SmWorld* w, int at, SmState* s) {
	const btRigidBody& b = w->rig(at);
	btQuaternion q;
	b.getWorldTransform().getBasis().getRotation(q);
	put(s->pos, b.getWorldTransform().getOrigin());
	s->rot[0] = q.x(); s->rot[1] = q.y(); s->rot[2] = q.z(); s->rot[3] = q.w();
	put(s->lin, b.getLinearVelocity());
	put(s->ang, b.getAngularVelocity());
	put(s->ilin, b.getInterpolationLinearVelocity());
	put(s->iang, b.getInterpolationAngularVelocity());
	put(s->force, b.getTotalForce());
	put(s->torque, b.getTotalTorque());
}

// The plugin counts places from the middle of all bodies and picks a new middle each frame.
void sm_recentre(SmWorld* w, const float* was, const float* now) {
	for (auto& b : w->world.bones) {
		b->m_rig.getWorldTransform().getOrigin() += vec(was);
		b->m_rig.getWorldTransform().getOrigin() -= vec(now);
	}
}

// `SkyrimSystem::dampRootRotation` of `count` systems, one after the other on the same skeleton. `last` is what each
// remembers, and only a turn that it holds back changes that. Whether one that was held back already counts as too fast for the
// next is a matter of rounding, so this is the plugin's own arithmetic. False: nothing was too fast, and `turn` stays.
int sm_limit_turn(float* last, int count, float* turn, float most) {
	const auto quat = [](const float* q) { return btQuaternion(q[0], q[1], q[2], q[3]); };
	const auto keep = [](float* to, const btQuaternion& q) { to[0] = q.x(); to[1] = q.y(); to[2] = q.z(); to[3] = q.w(); };
	btMatrix3x3 skeleton(quat(turn).normalized());
	bool held = false;
	for (float* mine = last; mine != last + 4 * count; mine += 4) {
		btQuaternion now;
		skeleton.getRotation(now);
		btVector3 axis;
		btScalar angle;
		btTransformUtil::calculateDiffAxisAngleQuaternion(quat(mine), now, axis, angle);
		if (angle < -most || angle > most) {
			const btQuaternion clamped = btQuaternion(axis, btClamped(angle, -most, most)) * quat(mine);
			keep(mine, clamped);
			skeleton.setRotation(clamped.normalized());
			held = true;
		}
	}
	if (held) {
		btQuaternion now;
		skeleton.getRotation(now);
		keep(turn, now);
	}
	return held;
}

// Speeds that bring a body that follows the skeleton to its place in `time` seconds (SkyrimBone::readTransform).
void sm_follow(SmWorld* w, int at, const float* pos, const float* rot, float time) {
	btRigidBody& b = w->rig(at);
	btVector3 lin, ang;
	btTransformUtil::calculateVelocity(b.getWorldTransform(), frame(pos, rot), time, lin, ang);
	b.setLinearVelocity(lin);
	b.setAngularVelocity(ang);
	b.setInterpolationLinearVelocity(lin);
	b.setInterpolationAngularVelocity(ang);
}

void sm_set_spring(SmWorld* w, int at, const SmSpring* s) {
	Spring& c = *w->springs[at];
	c.m_minDistance = s->shortest;
	c.m_maxDistance = s->longest;
	c.m_equilibriumPoint = s->rest;
	c.m_stiffness = s->stiffness;
	c.m_damping = s->damping;
	c.m_correctiveLimit = s->corrective != 0;
	c.m_hardLimit = s->hard != 0;
	c.overrideSolverIterations(s->rounds);
	c.setEnabled(s->enabled != 0);
}
void sm_add_spring(SmWorld* w, const SmSpring* s) {
	auto* c = new Spring(w->world.bones[s->a].get(), w->world.bones[s->b].get());
	w->add(c, c);
	sm_set_spring(w, static_cast<int>(w->joints.size()) - 1, s);
	w->world.addConstraint(c, true);
}

// What each spring keeps from one step to the next. 0 for the other kinds.
void sm_get_memory(const SmWorld* w, float* out) {
	for (const Spring* s : w->springs) *out++ = s ? s->oldDiff() : 0.0f;
}
void sm_set_memory(SmWorld* w, const float* in) {
	for (Spring* s : w->springs) {
		if (s)
			s->remember(*in);
		++in;
	}
}

// `SkinnedMeshSystem::projectHardLimits`, which the plugin does after each frame for the joints of one physics file, here
// `first` to `end`. It takes loose joints before grouped ones, which stand before `loose` here.
void sm_limit_springs(SmWorld* w, int first, int loose, int end) {
	const auto all = w->springs.begin();
	std::vector<Spring*> hard(all + loose, all + end);
	hard.insert(hard.end(), all + first, all + loose);
	std::erase_if(hard, [](const Spring* s) { return !s || !s->m_hardLimit; });
	for (int pass = 0; pass < 6; ++pass) {
		bool moved = false;
		for (size_t i = 0; i < hard.size(); ++i) {
			Spring* s = hard[pass % 2 ? hard.size() - 1 - i : i];
			if (s->isEnabled())
				moved |= s->projectMaxLength(s->m_maxDistance * 1.015f);
		}
		if (!moved)
			break;
	}
}

void sm_set_cone(SmWorld* w, int at, const SmCone* s) {
	auto& c = static_cast<btConeTwistConstraint&>(*w->joints[at]);
	c.setFrames(frame(s->frame_a.pos, s->frame_a.rot), frame(s->frame_b.pos, s->frame_b.rot));
	c.setLimit(s->swing1, s->swing2, s->twist, s->softness, s->bias, s->relaxation);
	c.setDamping(s->damping);
	c.setEnabled(s->enabled != 0);
}
// The plugin's class only adds how a joint grows with its bones.
void sm_add_cone(SmWorld* w, const SmCone* s) {
	auto* c = new btConeTwistConstraint(w->rig(s->a), w->rig(s->b), btTransform::getIdentity(), btTransform::getIdentity());
	c->enableMotor(false);
	w->add(c);
	sm_set_cone(w, static_cast<int>(w->joints.size()) - 1, s);
	w->world.addConstraint(c, true);
}

void sm_order(const int* depth, int count, int* order) {
	std::vector<int> o(count);
	std::iota(o.begin(), o.end(), 0);
	std::sort(o.begin(), o.end(), [&](int a, int b) { return depth[a] < depth[b]; });
	std::copy(o.begin(), o.end(), order);
}

void sm_step(SmWorld* w, float dt) {
	const unsigned was = _MM_GET_FLUSH_ZERO_MODE();
	_MM_SET_FLUSH_ZERO_MODE(_MM_FLUSH_ZERO_ON);
	w->world.one(dt);
	_MM_SET_FLUSH_ZERO_MODE(was);
}
}
